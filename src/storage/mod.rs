//! Everything the server keeps lives in files under the data folder:
//!
//! ```text
//! users.json            accounts (password hashes, linked Discord users)
//! sessions.json         who is logged in
//! discord.json          which Discord channels belong to which games
//! variants/<id>/        variant folders (variant.json, map.svg, render.json)
//! games/<id>/           one folder per game (see crate::game)
//! ```
//!
//! Files are written to a temporary file first and then renamed into place,
//! so a crash never leaves half a file behind.

use std::collections::{BTreeMap, HashMap};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use argon2::Argon2;
use argon2::password_hash::{PasswordHash, PasswordHasher, PasswordVerifier, SaltString};
use rand_core::{OsRng, RngCore};
use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};

use crate::game::settings::NotifyPrefs;

/// Writes `contents` to `path` atomically.
pub fn write_atomic(path: &Path, contents: &[u8]) -> Result<(), String> {
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir).map_err(|e| format!("{}: {e}", dir.display()))?;
    }
    let tmp = path.with_extension("tmp");
    std::fs::write(&tmp, contents).map_err(|e| format!("{}: {e}", tmp.display()))?;
    std::fs::rename(&tmp, path).map_err(|e| format!("{}: {e}", path.display()))
}

pub fn write_json<T: Serialize>(path: &Path, value: &T) -> Result<(), String> {
    let text = serde_json::to_string_pretty(value).map_err(|e| e.to_string())?;
    write_atomic(path, text.as_bytes())
}

pub fn read_json<T: DeserializeOwned>(path: &Path) -> Result<T, String> {
    let text = std::fs::read_to_string(path).map_err(|e| format!("{}: {e}", path.display()))?;
    serde_json::from_str(&text).map_err(|e| format!("{}: {e}", path.display()))
}

/// Reads a JSON file, or gives the default if it doesn't exist yet.
pub fn read_json_or_default<T: DeserializeOwned + Default>(path: &Path) -> Result<T, String> {
    if path.exists() {
        read_json(path)
    } else {
        Ok(T::default())
    }
}

/// Adds one line of JSON to a log file.
pub fn append_json_line<T: Serialize>(path: &Path, value: &T) -> Result<(), String> {
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir).map_err(|e| format!("{}: {e}", dir.display()))?;
    }
    let mut line = serde_json::to_string(value).map_err(|e| e.to_string())?;
    line.push('\n');
    let mut file = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(path)
        .map_err(|e| format!("{}: {e}", path.display()))?;
    file.write_all(line.as_bytes())
        .map_err(|e| format!("{}: {e}", path.display()))
}

/// Copies a folder (not recursively: variant folders are flat).
pub fn copy_dir(from: &Path, to: &Path) -> Result<(), String> {
    std::fs::create_dir_all(to).map_err(|e| format!("{}: {e}", to.display()))?;
    for entry in std::fs::read_dir(from).map_err(|e| format!("{}: {e}", from.display()))? {
        let entry = entry.map_err(|e| e.to_string())?;
        if entry.file_type().map_err(|e| e.to_string())?.is_file() {
            std::fs::copy(entry.path(), to.join(entry.file_name())).map_err(|e| e.to_string())?;
        }
    }
    Ok(())
}

pub fn now() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_secs())
}

/// A random string of lowercase letters and digits.
pub fn random_id(len: usize) -> String {
    const CHARS: &[u8] = b"abcdefghijkmnpqrstuvwxyz23456789";
    let mut bytes = vec![0u8; len];
    OsRng.fill_bytes(&mut bytes);
    bytes.iter().map(|b| CHARS[*b as usize % CHARS.len()] as char).collect()
}

// ----- Accounts ----------------------------------------------------------------

/// The longest user name, in characters.
const MAX_NAME: usize = 24;

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct Account {
    /// Empty for accounts the Discord bot made, which log in with a link
    /// from the bot instead.
    pub password_hash: String,
    pub created: u64,
    /// The linked Discord user's id.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub discord: Option<String>,
    /// How and when the bot tells them things.
    #[serde(default, skip_serializing_if = "is_default")]
    pub notify: NotifyPrefs,
}

fn is_default(prefs: &NotifyPrefs) -> bool {
    *prefs == NotifyPrefs::default()
}

/// Users and their sessions, kept in `users.json` and `sessions.json`.
#[derive(Debug)]
pub struct Accounts {
    users_file: PathBuf,
    sessions_file: PathBuf,
    users: BTreeMap<String, Account>,
    /// Session token to user name.
    sessions: BTreeMap<String, String>,
}

impl Accounts {
    pub fn load(data: &Path) -> Result<Accounts, String> {
        let users_file = data.join("users.json");
        let sessions_file = data.join("sessions.json");
        Ok(Accounts {
            users: read_json_or_default(&users_file)?,
            sessions: read_json_or_default(&sessions_file)?,
            users_file,
            sessions_file,
        })
    }

    /// Creates an account and logs it in; returns the session token.
    pub fn register(&mut self, name: &str, password: &str) -> Result<String, String> {
        let valid = (2..=MAX_NAME).contains(&name.chars().count())
            && name.chars().all(|c| c.is_alphanumeric() || c == '_' || c == '-');
        if !valid {
            return Err("user names are 2 to 24 letters, digits, - or _".into());
        }
        if password.chars().count() < 6 {
            return Err("the password must be at least 6 characters".into());
        }
        if self.find(name).is_some() {
            return Err(format!("the name {name} is taken"));
        }
        let salt = SaltString::generate(&mut OsRng);
        let password_hash = Argon2::default()
            .hash_password(password.as_bytes(), &salt)
            .map_err(|e| e.to_string())?
            .to_string();
        self.users.insert(
            name.to_string(),
            Account {
                password_hash,
                created: now(),
                discord: None,
                notify: NotifyPrefs::default(),
            },
        );
        write_json(&self.users_file, &self.users)?;
        self.new_session(name)
    }

    /// Checks a password and starts a session; returns the user's name as
    /// registered (names are matched ignoring case) and the token.
    pub fn login(&mut self, name: &str, password: &str) -> Result<(String, String), String> {
        let wrong = || "wrong user name or password".to_string();
        let name = self.find(name).ok_or_else(wrong)?.to_string();
        if self.users[&name].password_hash.is_empty() {
            return Err(format!(
                "{name} plays through Discord and has no password: send the bot .web for a login link"
            ));
        }
        let hash = PasswordHash::new(&self.users[&name].password_hash).map_err(|e| e.to_string())?;
        Argon2::default()
            .verify_password(password.as_bytes(), &hash)
            .map_err(|_| wrong())?;
        let token = self.new_session(&name)?;
        Ok((name, token))
    }

    pub fn logout(&mut self, token: &str) -> Result<(), String> {
        if self.sessions.remove(token).is_some() {
            write_json(&self.sessions_file, &self.sessions)?;
        }
        Ok(())
    }

    pub fn user_for(&self, token: &str) -> Option<&str> {
        self.sessions.get(token).map(String::as_str)
    }

    fn find(&self, name: &str) -> Option<&str> {
        self.users
            .keys()
            .find(|k| k.to_lowercase() == name.to_lowercase())
            .map(String::as_str)
    }

    /// The account linked to a Discord user.
    pub fn by_discord(&self, id: &str) -> Option<&str> {
        self.users
            .iter()
            .find(|(_, a)| a.discord.as_deref() == Some(id))
            .map(|(name, _)| name.as_str())
    }

    /// The Discord user linked to an account.
    pub fn discord_of(&self, user: &str) -> Option<&str> {
        self.users.get(user)?.discord.as_deref()
    }

    /// A user's notification preferences (the defaults for unknown users).
    pub fn notify_of(&self, user: &str) -> NotifyPrefs {
        self.users.get(user).map(|a| a.notify.clone()).unwrap_or_default()
    }

    pub fn set_notify(&mut self, user: &str, prefs: NotifyPrefs) -> Result<(), String> {
        prefs.validate()?;
        self.users.get_mut(user).ok_or("no such user")?.notify = prefs;
        write_json(&self.users_file, &self.users)
    }

    /// The account of a Discord user, made the first time they need one: it
    /// is named after them (`name` is their Discord user name) and has no
    /// password. Returns the account name and whether it is new.
    pub fn for_discord(&mut self, id: &str, name: &str) -> Result<(String, bool), String> {
        if let Some(user) = self.by_discord(id) {
            return Ok((user.to_string(), false));
        }
        let mut base: String = name
            .chars()
            .filter(|c| c.is_alphanumeric() || *c == '_' || *c == '-')
            .take(20)
            .collect();
        if base.chars().count() < 2 {
            base = format!("player{base}");
        }
        let user = std::iter::once(base.clone())
            .chain((2..).map(|n| format!("{base}{n}")))
            .find(|n| self.find(n).is_none())
            .expect("some number is free");
        self.users.insert(
            user.clone(),
            Account {
                password_hash: String::new(),
                created: now(),
                discord: Some(id.to_string()),
                notify: NotifyPrefs::default(),
            },
        );
        write_json(&self.users_file, &self.users)?;
        Ok((user, true))
    }

    /// Links a Discord user to `user`. If the bot had already made an account
    /// for them, that account is deleted and its name returned, so its games
    /// can be handed over.
    pub fn link_discord(&mut self, user: &str, id: &str) -> Result<Option<String>, String> {
        let replaced = match self.by_discord(id) {
            Some(other) if other == user => return Ok(None),
            Some(other) if !self.users[other].password_hash.is_empty() => {
                return Err(format!("that Discord account is already linked to {other}"));
            }
            Some(other) => Some(other.to_string()),
            None => None,
        };
        if let Some(old) = &replaced {
            self.users.remove(old);
            self.sessions.retain(|_, u| u != old);
            write_json(&self.sessions_file, &self.sessions)?;
        }
        self.users.get_mut(user).ok_or("no such user")?.discord = Some(id.to_string());
        write_json(&self.users_file, &self.users)?;
        Ok(replaced)
    }

    /// Logs `user` in without a password (from a link the bot sent them).
    pub fn new_session(&mut self, name: &str) -> Result<String, String> {
        let mut bytes = [0u8; 32];
        OsRng.fill_bytes(&mut bytes);
        let token: String = bytes.iter().map(|b| format!("{b:02x}")).collect();
        self.sessions.insert(token.clone(), name.to_string());
        write_json(&self.sessions_file, &self.sessions)?;
        Ok(token)
    }
}

/// Slows down password guessing: after [`LoginAttempts::FREE`] wrong
/// passwords in a row for a name, each further try has to wait
/// [`LoginAttempts::WAIT`] after the last wrong one.
///
/// Counted per name (ignoring case, as logging in does) and for unknown names
/// too, so the limit doesn't tell which names exist. Kept in memory only.
#[derive(Debug, Default)]
pub struct LoginAttempts {
    /// Lowercase name to the number of wrong tries and the time of the last.
    failed: HashMap<String, (u32, Instant)>,
}

impl LoginAttempts {
    const FREE: u32 = 3;
    const WAIT: Duration = Duration::from_secs(30);
    /// Wrong tries are forgotten after this long without another.
    const FORGET: Duration = Duration::from_secs(15 * 60);

    /// How many seconds `name` must still wait before the next try, if any.
    pub fn wait(&self, name: &str, now: Instant) -> Option<u64> {
        let (count, last) = self.failed.get(&name.to_lowercase())?;
        let left = Self::WAIT.saturating_sub(now.saturating_duration_since(*last));
        (*count >= Self::FREE && !left.is_zero()).then(|| left.as_secs_f64().ceil() as u64)
    }

    pub fn failed(&mut self, name: &str, now: Instant) {
        self.failed
            .retain(|_, (_, last)| now.saturating_duration_since(*last) < Self::FORGET);
        // No account has a longer name, so don't spend memory on those.
        if name.chars().count() > MAX_NAME {
            return;
        }
        let entry = self.failed.entry(name.to_lowercase()).or_insert((0, now));
        *entry = (entry.0.saturating_add(1), now);
    }

    pub fn succeeded(&mut self, name: &str) {
        self.failed.remove(&name.to_lowercase());
    }
}

/// Short-lived one-time codes, each standing for a user: codes for linking
/// a Discord account, and login links sent by the bot.
#[derive(Debug, Default)]
pub struct Tickets {
    /// Code to user and expiry time.
    codes: HashMap<String, (String, u64)>,
}

impl Tickets {
    /// A new code of `len` characters for `user`, valid for `seconds`.
    pub fn issue(&mut self, user: &str, len: usize, seconds: u64) -> String {
        let now = now();
        self.codes.retain(|_, (_, expires)| *expires > now);
        let code = random_id(len);
        self.codes.insert(code.clone(), (user.to_string(), now + seconds));
        code
    }

    /// The user a code stands for; each code works once.
    pub fn redeem(&mut self, code: &str) -> Option<String> {
        let (user, expires) = self.codes.remove(&code.trim().to_lowercase())?;
        (expires > now()).then_some(user)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn accounts() {
        let dir = std::env::temp_dir().join(format!("dork-accounts-{}", random_id(8)));
        std::fs::create_dir_all(&dir).unwrap();
        let mut a = Accounts::load(&dir).unwrap();
        let token = a.register("Viktor", "hunter22").unwrap();
        assert_eq!(a.user_for(&token), Some("Viktor"));
        assert!(a.register("viktor", "something").is_err(), "names ignore case");
        assert!(a.register("x", "something").is_err());
        assert!(a.register("anna", "short").is_err());
        assert!(a.login("viktor", "wrong!!").is_err());
        let (name, t2) = a.login("VIKTOR", "hunter22").unwrap();
        assert_eq!(name, "Viktor");

        // Everything survives a restart.
        let mut b = Accounts::load(&dir).unwrap();
        assert_eq!(b.user_for(&t2), Some("Viktor"));
        b.logout(&t2).unwrap();
        assert_eq!(Accounts::load(&dir).unwrap().user_for(&t2), None);
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn login_attempts() {
        let start = Instant::now();
        let at = |seconds| start + Duration::from_secs(seconds);
        let mut l = LoginAttempts::default();
        for _ in 0..3 {
            assert_eq!(l.wait("Viktor", start), None, "three tries are free");
            l.failed("Viktor", start);
        }
        assert_eq!(l.wait("viktor", start), Some(30), "names ignore case");
        assert_eq!(l.wait("viktor", at(29)), Some(1));
        assert_eq!(l.wait("anna", start), None, "others aren't held up");

        // One more try after the wait, then another wait.
        assert_eq!(l.wait("viktor", at(30)), None);
        l.failed("viktor", at(30));
        assert_eq!(l.wait("viktor", at(31)), Some(29));

        // Logging in starts over, and so does staying away.
        l.succeeded("VIKTOR");
        l.failed("viktor", at(32));
        assert_eq!(l.wait("viktor", at(32)), None);
        l.failed("viktor", at(32));
        l.failed("viktor", at(32));
        l.failed("anna", at(32 + 15 * 60));
        assert_eq!(l.failed.len(), 1, "viktor's tries are forgotten");

        l.failed(&"x".repeat(1000), at(32 + 15 * 60));
        assert_eq!(l.failed.len(), 1);
    }

    #[test]
    fn discord_accounts() {
        let dir = std::env::temp_dir().join(format!("dork-accounts-{}", random_id(8)));
        std::fs::create_dir_all(&dir).unwrap();
        let mut a = Accounts::load(&dir).unwrap();
        a.register("Viktor", "hunter22").unwrap();

        // The bot makes accounts named after Discord users, avoiding taken names.
        assert_eq!(a.for_discord("111", "viktor").unwrap(), ("viktor2".to_string(), true));
        assert_eq!(
            a.for_discord("111", "whatever").unwrap(),
            ("viktor2".to_string(), false)
        );
        assert_eq!(a.for_discord("222", "Ä.n.n.a!").unwrap().0, "Änna");
        assert_eq!(a.for_discord("333", "x").unwrap().0, "playerx");
        assert!(a.login("viktor2", "").unwrap_err().contains(".web"));

        // Linking the website account takes over from the bot's account.
        assert_eq!(a.link_discord("Viktor", "111").unwrap().as_deref(), Some("viktor2"));
        assert_eq!(a.by_discord("111"), Some("Viktor"));
        assert_eq!(a.discord_of("Viktor"), Some("111"));
        assert!(a.find("viktor2").is_none());
        assert_eq!(a.link_discord("Viktor", "111").unwrap(), None);
        a.register("anna", "secret!").unwrap();
        assert!(a.link_discord("anna", "111").is_err(), "Viktor has a password");

        let mut t = Tickets::default();
        let code = t.issue("anna", 6, 60);
        assert_eq!(t.redeem(&code.to_uppercase()).as_deref(), Some("anna"));
        assert_eq!(t.redeem(&code), None, "once only");
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
