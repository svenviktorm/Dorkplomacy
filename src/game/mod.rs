//! Games on the server. Each game is a folder:
//!
//! ```text
//! games/<id>/
//!   meta.json          name, variant, GM, who plays which power, who is ready, past phases
//!   game.json          the current state (the engine's save format, with pending orders)
//!   variant/           copy of the variant folder the game was created from
//!   phases/
//!     001_S1901M/
//!       submissions.jsonl  every submission as typed: time, user, power, text, outcome
//!       orders.txt         every power's final orders, in standard notation
//!       before.json        the game just before adjudication (position + orders)
//!       results.json       how each order went
//!       orders.svg         the map with all orders, failed ones in red
//! ```
//!
//! The current phase's folder only has `submissions.jsonl` until the phase
//! is processed.
//!
//! A game's [`settings`] say when phases end (`deadline`), what happens when
//! a player sent no orders by then, and where the Discord bot posts.
//!
//! A *sandbox* is a game for trying out tactics: its owner orders for every
//! power, processes phases whenever they like, can go back to any earlier
//! phase (with the orders given then) and can set up any position by hand.

use std::collections::{BTreeMap, BTreeSet};
use std::fmt::Write as _;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use dorkplomacy_engine::game::{PhaseKind, Season};
use dorkplomacy_engine::map::Terrain;
use dorkplomacy_engine::variant::TerritoryType;
use dorkplomacy_engine::{Game, OrderError, Phase, PhaseOptions, Power, Submission, Unit, UnitType};
use dorkplomacy_render::{Renderer, Scene, load_variant};
use serde::{Deserialize, Serialize};

use crate::storage::{append_json_line, copy_dir, now, random_id, read_json, write_atomic, write_json};

pub mod settings;

pub use settings::Settings;
use settings::{Missed, Schedule};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Status {
    /// Players are joining; no orders yet.
    Forming,
    Active,
    Finished,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct GameMeta {
    pub id: String,
    pub name: String,
    /// The variant folder the game was created from.
    pub variant: String,
    pub gm: String,
    pub created: u64,
    pub status: Status,
    /// Power key to the user playing it.
    #[serde(default)]
    pub players: BTreeMap<String, String>,
    /// Powers whose orders are final for this phase.
    #[serde(default)]
    pub ready: BTreeSet<String>,
    /// Processed phases, oldest first.
    #[serde(default)]
    pub phases: Vec<PhaseEntry>,
    /// A sandbox: `gm` orders for every power (see the module docs).
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub sandbox: bool,
    /// When the current phase is processed, ready or not (Unix seconds).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub deadline: Option<u64>,
    /// What older games had instead of `settings.schedule`: seconds each
    /// new phase gets. Read when loading, never written.
    #[serde(default, skip_serializing)]
    phase_length: Option<u64>,
    #[serde(default)]
    pub settings: Settings,
    /// Stopped at a deadline because players sent no orders: no deadline
    /// until the game master resumes it (or everyone is ready).
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub paused: bool,
    /// How often this phase's deadline has been moved for missing orders.
    #[serde(default, skip_serializing_if = "is_zero")]
    pub extensions: u32,
    /// Recent things worth telling the players (the latest last).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub notices: Vec<Notice>,
}

fn is_zero(n: &u32) -> bool {
    *n == 0
}

/// Something that happened at a deadline, for the bot to post.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Notice {
    /// Counts up from 1 over the game's life.
    pub n: u64,
    pub time: u64,
    pub phase: Phase,
    pub kind: NoticeKind,
    /// The powers whose players sent no orders.
    pub missing: Vec<String>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum NoticeKind {
    /// The deadline moved to `until` (the `count`th time of `of`).
    Extended {
        until: u64,
        count: u32,
        of: u32,
    },
    Paused,
}

/// How many notices a game keeps.
const NOTICES: usize = 20;

/// A position set up by hand in a sandbox.
#[derive(Clone, Debug, Deserialize)]
pub struct PositionEdit {
    pub year: u16,
    /// Spring or Fall (a movement phase) or Winter (builds).
    pub season: Season,
    pub units: Vec<PlacedUnit>,
    /// Supply center to the power owning it; unowned centers are left out.
    #[serde(default)]
    pub centers: BTreeMap<String, String>,
}

#[derive(Clone, Debug, Deserialize)]
pub struct PlacedUnit {
    pub power: String,
    /// "A Par", "F Spa/nc".
    pub unit: String,
}

/// A sandbox power's orders and what it could order.
#[derive(Clone, Debug, Serialize)]
pub struct PowerOrders {
    pub orders: Vec<String>,
    pub options: PhaseOptions,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct PhaseEntry {
    /// Folder under `phases/`.
    pub dir: String,
    pub phase: Phase,
    pub label: String,
    pub processed: u64,
}

/// `results.json` of a processed phase.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct ResultsFile {
    pub phase: Phase,
    pub label: String,
    pub results: Vec<ResultLine>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct ResultLine {
    pub power: String,
    pub order: String,
    pub result: String,
}

#[derive(Serialize)]
struct SubmissionLog<'a> {
    time: u64,
    user: &'a str,
    power: &'a str,
    text: &'a str,
    accepted: Vec<String>,
    errors: &'a [OrderError],
}

pub struct GameEntry {
    pub dir: PathBuf,
    pub meta: GameMeta,
    pub game: Game,
    pub renderer: Renderer,
    /// Deleted by the game master: nothing is saved any more.
    deleted: bool,
}

/// "001_S1901M": the folder of the `index`th phase (1-based).
fn phase_dir_name(index: usize, phase: Phase) -> String {
    let season = match phase.season {
        Season::Spring => 'S',
        Season::Fall => 'F',
        Season::Winter => 'W',
    };
    let kind = match phase.kind {
        PhaseKind::Movement => 'M',
        PhaseKind::Retreat => 'R',
        PhaseKind::Adjustment => 'A',
    };
    format!("{index:03}_{season}{}{kind}", phase.year)
}

pub fn phase_label(phase: Phase) -> String {
    let kind = match phase.kind {
        PhaseKind::Movement => "Movement",
        PhaseKind::Retreat => "Retreats",
        PhaseKind::Adjustment => "Builds",
    };
    format!("{:?} {} {kind}", phase.season, phase.year)
}

impl GameEntry {
    /// A new game with the default settings.
    #[cfg(test)]
    pub fn create(games: &Path, variants: &Path, variant: &str, name: &str, gm: &str) -> Result<GameEntry, String> {
        Self::create_with(games, variants, variant, name, gm, Settings::default())
    }

    /// A new game with these settings.
    pub fn create_with(
        games: &Path,
        variants: &Path,
        variant: &str,
        name: &str,
        gm: &str,
        settings: Settings,
    ) -> Result<GameEntry, String> {
        if !crate::variant::valid_id(variant) || !variants.join(variant).is_dir() {
            return Err(format!("no variant {variant}"));
        }
        settings.validate()?;
        let mut entry = Self::create_in(games, &variants.join(variant), variant, name, gm, None)?;
        entry.meta.settings = settings;
        entry.save()?;
        Ok(entry)
    }

    /// A new sandbox owned by `owner`, playing the variant in the folder
    /// `art` (named `variant`), from `start` or else the opening position.
    pub fn create_sandbox(
        games: &Path,
        art: &Path,
        variant: &str,
        name: &str,
        owner: &str,
        start: Option<Game>,
    ) -> Result<GameEntry, String> {
        Self::create_in(games, art, variant, name, owner, Some(start))
    }

    /// `sandbox` is `None` for a normal game, or the sandbox's start.
    fn create_in(
        games: &Path,
        source: &Path,
        variant: &str,
        name: &str,
        gm: &str,
        sandbox: Option<Option<Game>>,
    ) -> Result<GameEntry, String> {
        let name = name.trim();
        if name.is_empty() || name.chars().count() > 60 {
            return Err("give the game a name (up to 60 characters)".into());
        }
        let id = loop {
            let id = random_id(6);
            if !games.join(&id).exists() {
                break id;
            }
        };
        let dir = games.join(&id);
        let art = dir.join("variant");
        copy_dir(source, &art)?;
        let game = match &sandbox {
            Some(Some(start)) => start.clone(),
            _ => Game::new(Arc::new(load_variant(&art)?)),
        };
        let renderer = Renderer::from_folder(game.shared_map(), &art)?;
        let entry = GameEntry {
            dir,
            meta: GameMeta {
                id,
                name: name.to_string(),
                variant: variant.to_string(),
                gm: gm.to_string(),
                created: now(),
                status: if sandbox.is_some() {
                    Status::Active
                } else {
                    Status::Forming
                },
                players: BTreeMap::new(),
                ready: BTreeSet::new(),
                phases: Vec::new(),
                sandbox: sandbox.is_some(),
                deadline: None,
                phase_length: None,
                settings: Settings::default(),
                paused: false,
                extensions: 0,
                notices: Vec::new(),
            },
            game,
            renderer,
            deleted: false,
        };
        entry.save()?;
        Ok(entry)
    }

    pub fn load(dir: &Path) -> Result<GameEntry, String> {
        let mut meta: GameMeta = read_json(&dir.join("meta.json"))?;
        if let Some(seconds) = meta.phase_length.take()
            && meta.settings.schedule == Schedule::None
        {
            meta.settings.schedule = Schedule::Hours { seconds };
        }
        let game: Game = read_json(&dir.join("game.json"))?;
        let renderer = Renderer::from_folder(game.shared_map(), &dir.join("variant"))?;
        Ok(GameEntry {
            dir: dir.to_path_buf(),
            meta,
            game,
            renderer,
            deleted: false,
        })
    }

    fn save(&self) -> Result<(), String> {
        if self.deleted {
            return Err("this game has been deleted".into());
        }
        write_json(&self.dir.join("game.json"), &self.game)?;
        write_json(&self.dir.join("meta.json"), &self.meta)
    }

    pub fn key(&self, power: Power) -> &str {
        &self.game.map().power(power).key
    }

    pub fn power(&self, key: &str) -> Option<Power> {
        self.game.map().powers().find(|&p| self.key(p) == key)
    }

    /// The power `user` plays, if any.
    pub fn power_of(&self, user: &str) -> Option<Power> {
        let key = self.meta.players.iter().find(|(_, u)| *u == user)?.0;
        self.power(key)
    }

    fn my_power(&self, user: &str) -> Result<Power, String> {
        self.power_of(user)
            .ok_or_else(|| "you are not playing in this game".to_string())
    }

    fn require_gm(&self, user: &str) -> Result<(), String> {
        if user == self.meta.gm {
            Ok(())
        } else if self.meta.sandbox {
            Err(format!("this is {}'s sandbox; only they can change it", self.meta.gm))
        } else {
            Err("only the game master can do that".into())
        }
    }

    fn require_sandbox(&self, user: &str) -> Result<(), String> {
        if !self.meta.sandbox {
            return Err("that only works in a sandbox".into());
        }
        self.require_gm(user)
    }

    fn not_in_sandbox(&self) -> Result<(), String> {
        if self.meta.sandbox {
            Err("a sandbox has no players: its owner orders for every power".into())
        } else {
            Ok(())
        }
    }

    /// The power `user` orders for: their own, or in a sandbox the one
    /// they name.
    fn acting_power(&self, user: &str, power: Option<&str>) -> Result<Power, String> {
        if self.meta.sandbox {
            self.require_gm(user)?;
            let key = power.ok_or("say which power to order for")?;
            return self.power(key).ok_or_else(|| format!("there is no power {key}"));
        }
        let mine = self.my_power(user)?;
        match power {
            Some(key) if key != self.key(mine) => Err(format!("you play {}", self.game.power_name(mine))),
            _ => Ok(mine),
        }
    }

    fn require_active(&self) -> Result<(), String> {
        match self.meta.status {
            Status::Active => Ok(()),
            Status::Forming => Err("the game hasn't started yet".into()),
            Status::Finished => Err("the game is over".into()),
        }
    }

    fn current_dir(&self) -> PathBuf {
        self.dir
            .join("phases")
            .join(phase_dir_name(self.meta.phases.len() + 1, self.game.phase))
    }

    // ----- Lobby ---------------------------------------------------------------

    pub fn join(&mut self, user: &str, power_key: &str) -> Result<(), String> {
        self.not_in_sandbox()?;
        if self.meta.status == Status::Finished {
            return Err("the game is over".into());
        }
        let power = self
            .power(power_key)
            .ok_or_else(|| format!("there is no power {power_key}"))?;
        if self.game.map().is_neutral(power) {
            return Err(format!("{} is neutral: nobody plays it", self.game.power_name(power)));
        }
        if let Some(other) = self.meta.players.get(power_key) {
            return Err(format!("{} is already played by {other}", self.game.power_name(power)));
        }
        if let Some(mine) = self.power_of(user) {
            return Err(format!("you already play {}", self.game.power_name(mine)));
        }
        self.meta.players.insert(power_key.to_string(), user.to_string());
        let full = self
            .game
            .map()
            .playable_powers()
            .all(|p| self.meta.players.contains_key(self.key(p)));
        if self.meta.settings.auto_start && full && self.meta.status == Status::Forming {
            return self.begin();
        }
        self.save()
    }

    /// Leaving is only possible before the game starts.
    pub fn leave(&mut self, user: &str) -> Result<(), String> {
        self.not_in_sandbox()?;
        if self.meta.status != Status::Forming {
            return Err("you can only leave before the game starts".into());
        }
        let power = self.my_power(user)?;
        let key = self.key(power).to_string();
        self.meta.players.remove(&key);
        self.save()
    }

    pub fn start(&mut self, user: &str) -> Result<(), String> {
        self.require_gm(user)?;
        if self.meta.status != Status::Forming {
            return Err("the game has already started".into());
        }
        if self.meta.players.is_empty() {
            return Err("nobody has joined yet".into());
        }
        self.begin()
    }

    fn begin(&mut self) -> Result<(), String> {
        self.meta.status = Status::Active;
        self.next_deadline();
        self.save()
    }

    /// The game master deletes the game: its folder moves into `trash` (as
    /// `<id>-<time>`, so it can be put back by hand), and nothing more can be
    /// done with it. The caller forgets the game.
    pub fn delete(&mut self, user: &str, trash: &Path) -> Result<(), String> {
        self.require_gm(user)?;
        std::fs::create_dir_all(trash).map_err(|e| format!("{}: {e}", trash.display()))?;
        let to = trash.join(format!("{}-{}", self.meta.id, now()));
        std::fs::rename(&self.dir, &to).map_err(|e| format!("can't move {}: {e}", self.dir.display()))?;
        self.deleted = true;
        self.meta.status = Status::Finished;
        self.meta.deadline = None;
        self.dir = to;
        Ok(())
    }

    /// Hands a power's seat (and the GM's) from one user to another, when
    /// two accounts are merged. Returns whether anything changed.
    pub fn rename_user(&mut self, from: &str, to: &str) -> Result<bool, String> {
        let mut changed = false;
        if self.meta.gm == from {
            self.meta.gm = to.to_string();
            changed = true;
        }
        for player in self.meta.players.values_mut() {
            if player == from {
                *player = to.to_string();
                changed = true;
            }
        }
        if changed {
            self.save()?;
        }
        Ok(changed)
    }

    // ----- Deadlines -------------------------------------------------------------

    /// Sets when the current phase is processed (`None`: only when everyone
    /// is ready or the GM says so).
    pub fn set_deadline(&mut self, user: &str, deadline: Option<u64>) -> Result<(), String> {
        self.not_in_sandbox()?;
        self.require_gm(user)?;
        self.require_active()?;
        self.meta.deadline = deadline;
        self.save()
    }

    /// Sets how long each new phase gets (`None`: no deadlines). The
    /// current phase gets a deadline too if it has none.
    pub fn set_phase_length(&mut self, user: &str, seconds: Option<u64>) -> Result<(), String> {
        let mut settings = self.meta.settings.clone();
        settings.schedule = match seconds {
            Some(seconds) => Schedule::Hours { seconds },
            None => Schedule::None,
        };
        self.set_settings(user, settings)
    }

    /// The game master changes the settings. A new schedule applies to the
    /// current phase too, from now.
    pub fn set_settings(&mut self, user: &str, settings: Settings) -> Result<(), String> {
        self.not_in_sandbox()?;
        self.require_gm(user)?;
        if self.meta.status == Status::Finished {
            return Err("the game is over".into());
        }
        settings.validate()?;
        let old = std::mem::replace(&mut self.meta.settings, settings);
        let s = &self.meta.settings;
        let timing_changed = (&old.schedule, old.short_phases, old.min_phase, &old.timezone)
            != (&s.schedule, s.short_phases, s.min_phase, &s.timezone);
        if self.meta.status == Status::Active && !self.meta.paused && (timing_changed || self.meta.deadline.is_none()) {
            self.meta.deadline = self.meta.settings.deadline_after(now(), self.game.phase.kind);
        }
        self.save()
    }

    /// Where the Discord bot posts this game (the bot checks who may change it).
    pub fn set_discord_channel(&mut self, channel: Option<String>) -> Result<(), String> {
        if self.meta.settings.discord_channel != channel {
            self.meta.settings.discord_channel = channel;
            self.save()?;
        }
        Ok(())
    }

    /// The deadline for a phase that has just begun.
    fn next_deadline(&mut self) {
        self.meta.paused = false;
        self.meta.extensions = 0;
        self.meta.deadline = match self.meta.status {
            Status::Active if !self.meta.sandbox => self.meta.settings.deadline_after(now(), self.game.phase.kind),
            _ => None,
        };
    }

    /// The game master restarts a paused game: the phase gets a new deadline
    /// from now.
    pub fn resume(&mut self, user: &str) -> Result<(), String> {
        self.require_gm(user)?;
        self.require_active()?;
        if !self.meta.paused {
            return Err("the game isn't paused".into());
        }
        let extensions = self.meta.extensions;
        self.next_deadline();
        self.meta.extensions = extensions;
        self.save()
    }

    /// Powers that have to order this phase but have sent no orders at all.
    pub fn missing(&self) -> Vec<Power> {
        self.waiting_for()
            .into_iter()
            .filter(|&p| self.game.orders_of(p).is_empty())
            .collect()
    }

    fn notice(&mut self, kind: NoticeKind, missing: &[Power]) {
        let n = self.meta.notices.last().map_or(1, |l| l.n + 1);
        let missing = missing.iter().map(|&p| self.key(p).to_string()).collect();
        self.meta.notices.push(Notice {
            n,
            time: now(),
            phase: self.game.phase,
            kind,
            missing,
        });
        let extra = self.meta.notices.len().saturating_sub(NOTICES);
        self.meta.notices.drain(..extra);
    }

    /// At the deadline: processes the phase, or (if players sent no orders
    /// and the settings say so) moves the deadline or pauses the game.
    /// Returns whether anything changed.
    pub fn process_if_overdue(&mut self, now: u64) -> Result<bool, String> {
        if self.meta.status != Status::Active || !self.meta.deadline.is_some_and(|d| d <= now) {
            return Ok(false);
        }
        let missing = self.missing();
        if !missing.is_empty() {
            match self.meta.settings.missed {
                Missed::Extend { seconds, times } if self.meta.extensions < times => {
                    self.meta.extensions += 1;
                    let until = now + seconds;
                    self.meta.deadline = Some(until);
                    let kind = NoticeKind::Extended {
                        until,
                        count: self.meta.extensions,
                        of: times,
                    };
                    self.notice(kind, &missing);
                    self.save()?;
                    return Ok(true);
                }
                Missed::Pause => {
                    self.meta.paused = true;
                    self.meta.deadline = None;
                    self.notice(NoticeKind::Paused, &missing);
                    self.save()?;
                    return Ok(true);
                }
                _ => {}
            }
        }
        if let Err(e) = self.process_until_waiting() {
            // Don't try again every few seconds.
            self.meta.deadline = None;
            self.save()?;
            return Err(e);
        }
        Ok(true)
    }

    // ----- Orders --------------------------------------------------------------

    /// Replaces the orders of the user's power (in a sandbox: of `power`)
    /// with `text`.
    pub fn submit(&mut self, user: &str, power: Option<&str>, text: &str) -> Result<Submission, String> {
        self.send_orders(user, power, text, false)
    }

    /// Adds the orders in `text` to those already given; an order for a
    /// unit that has one replaces it (see [`Game::amend`]).
    pub fn amend(&mut self, user: &str, power: Option<&str>, text: &str) -> Result<Submission, String> {
        self.send_orders(user, power, text, true)
    }

    /// Removes the orders for the units in `which` (one per line or comma:
    /// "A Par", "Par", "Build F Bre"), or every order for "all". Returns the
    /// orders removed.
    pub fn remove_orders(&mut self, user: &str, power: Option<&str>, which: &str) -> Result<Vec<String>, String> {
        self.require_active()?;
        let power = self.acting_power(user, power)?;
        self.require_not_ready(power)?;
        let removed = if which.trim().eq_ignore_ascii_case("all") {
            let all = self.game.orders_of(power);
            self.game.clear_orders(power);
            all
        } else {
            let mut removed = Vec::new();
            for item in which.split([',', ';', '\n']).map(str::trim).filter(|i| !i.is_empty()) {
                let province =
                    find_province(self.game.map(), item).ok_or_else(|| format!("which unit is \"{item}\"?"))?;
                removed.extend(self.game.remove_order(power, province));
            }
            removed
        };
        self.save()?;
        Ok(removed)
    }

    fn require_not_ready(&self, power: Power) -> Result<(), String> {
        if self.meta.ready.contains(self.key(power)) {
            Err("your orders are marked ready; un-ready to change them".into())
        } else {
            Ok(())
        }
    }

    fn send_orders(&mut self, user: &str, power: Option<&str>, text: &str, amend: bool) -> Result<Submission, String> {
        self.require_active()?;
        let power = self.acting_power(user, power)?;
        self.require_not_ready(power)?;
        let key = self.key(power).to_string();
        let submission = if amend {
            self.game.amend(power, text)
        } else {
            self.game.submit(power, text)
        };
        append_json_line(
            &self.current_dir().join("submissions.jsonl"),
            &SubmissionLog {
                time: now(),
                user,
                power: &key,
                text,
                accepted: submission.accepted.iter().map(|a| a.order.clone()).collect(),
                errors: &submission.errors,
            },
        )?;
        self.save()?;
        Ok(submission)
    }

    pub fn options(&self, user: &str, power: Option<&str>) -> Result<PhaseOptions, String> {
        self.require_active()?;
        let power = self.acting_power(user, power)?;
        Ok(self.game.options(power))
    }

    /// In a sandbox: every power's orders and options.
    pub fn sandbox_orders(&self, user: &str) -> Result<BTreeMap<String, PowerOrders>, String> {
        self.require_sandbox(user)?;
        Ok(self
            .game
            .map()
            .powers()
            .map(|p| {
                let orders = PowerOrders {
                    orders: self.game.orders_of(p),
                    options: self.game.options(p),
                };
                (self.key(p).to_string(), orders)
            })
            .collect())
    }

    /// Marks the user's orders final (or not). Returns whether this made the
    /// phase run.
    pub fn set_ready(&mut self, user: &str, ready: bool) -> Result<bool, String> {
        if self.meta.sandbox {
            return Err("a sandbox doesn't wait for anyone: process the phase when you like".into());
        }
        self.require_active()?;
        let power = self.my_power(user)?;
        let key = self.key(power).to_string();
        if ready {
            self.meta.ready.insert(key);
        } else {
            self.meta.ready.remove(&key);
        }
        self.save()?;
        let may_run = self.meta.settings.early || self.meta.paused;
        if ready && may_run && self.everyone_ready() {
            self.process_until_waiting()?;
            return Ok(true);
        }
        Ok(false)
    }

    /// The GM runs the phase without waiting for everyone.
    pub fn force_process(&mut self, user: &str) -> Result<(), String> {
        self.require_gm(user)?;
        self.require_active()?;
        self.process_until_waiting()
    }

    /// Powers that have a player (in a sandbox: all of them) and something
    /// to order this phase.
    pub fn waiting_for(&self) -> Vec<Power> {
        self.game
            .map()
            .powers()
            .filter(|&p| {
                (self.meta.sandbox || self.meta.players.contains_key(self.key(p))) && self.game.has_orders_to_give(p)
            })
            .collect()
    }

    /// True when every power that has to order is ready (also when none has to).
    fn everyone_ready(&self) -> bool {
        self.waiting_for()
            .iter()
            .all(|&p| self.meta.ready.contains(self.key(p)))
    }

    /// Processes the phase, and then any retreat or build phases that only
    /// powers without a player have to order in.
    fn process_until_waiting(&mut self) -> Result<(), String> {
        for _ in 0..4 {
            self.process_phase()?;
            if self.meta.status != Status::Active
                || self.game.phase.kind == PhaseKind::Movement
                || !self.waiting_for().is_empty()
            {
                break;
            }
        }
        self.next_deadline();
        self.save()
    }

    /// Adjudicates the current phase and archives it (see the module docs).
    fn process_phase(&mut self) -> Result<(), String> {
        let dir = self.current_dir();
        let name = dir.file_name().expect("has a name").to_string_lossy().into_owned();
        let before = self.game.clone();
        write_json(&dir.join("before.json"), &before)?;
        let map = before.map();
        let mut orders = String::new();
        for power in map.powers() {
            let given = before.orders_of(power);
            if given.is_empty() && !before.has_orders_to_give(power) {
                continue;
            }
            let _ = writeln!(orders, "{}:", map.power_name(power));
            for order in given {
                let _ = writeln!(orders, "{order}");
            }
            orders.push('\n');
        }
        write_atomic(&dir.join("orders.txt"), orders.as_bytes())?;

        let report = self.game.process().map_err(|e| e.to_string())?.clone();
        let label = phase_label(report.phase);
        let results = ResultsFile {
            phase: report.phase,
            label: label.clone(),
            results: report
                .results
                .iter()
                .map(|r| ResultLine {
                    power: self.key(r.power).to_string(),
                    order: r.order.clone(),
                    result: r.result.clone(),
                })
                .collect(),
        };
        write_json(&dir.join("results.json"), &results)?;
        let svg = self.renderer.svg(&Scene::report(&before, &report));
        write_atomic(&dir.join("orders.svg"), svg.as_bytes())?;

        self.meta.phases.push(PhaseEntry {
            dir: name,
            phase: report.phase,
            label,
            processed: now(),
        });
        self.meta.ready.clear();
        if self.game.winner.is_some() {
            self.meta.status = Status::Finished;
        }
        self.save()
    }

    // ----- Reading -------------------------------------------------------------

    /// The current position with the orders `user` has submitted (nobody
    /// sees anyone else's orders before the phase is processed). A sandbox
    /// shows every power's orders.
    pub fn scene_for(&self, user: Option<&str>) -> Scene {
        if self.meta.sandbox {
            return Scene::pending(&self.game, self.game.map().powers());
        }
        let mine: Vec<Power> = user.and_then(|u| self.power_of(u)).into_iter().collect();
        Scene::pending(&self.game, mine)
    }

    /// The game as it was before phase `n` was processed (with the orders
    /// given then, which are public once a phase is processed), or for 0 the
    /// current position without anybody's orders.
    pub fn position_at(&self, n: usize) -> Result<Game, String> {
        if n == 0 {
            let mut game = self.game.clone();
            game.clear_all_orders();
            return Ok(game);
        }
        let dir = self.phase_dir(n).ok_or("there is no such phase")?;
        read_json(&dir.join("before.json"))
    }

    pub fn variant_dir(&self) -> PathBuf {
        self.dir.join("variant")
    }

    // ----- Sandbox ---------------------------------------------------------------

    /// Goes back to just before phase `n` was processed, with the orders
    /// given then; phase `n` and everything after it are forgotten.
    pub fn rewind(&mut self, user: &str, n: usize) -> Result<(), String> {
        self.require_sandbox(user)?;
        if n == 0 {
            return Err("there is no such phase".into());
        }
        let game = self.position_at(n)?;
        let phases = self.dir.join("phases");
        if let Ok(entries) = std::fs::read_dir(&phases) {
            for entry in entries.filter_map(Result::ok) {
                let name = entry.file_name().to_string_lossy().into_owned();
                if name
                    .get(..3)
                    .and_then(|i| i.parse::<usize>().ok())
                    .is_some_and(|i| i >= n)
                {
                    std::fs::remove_dir_all(entry.path()).map_err(|e| format!("{name}: {e}"))?;
                }
            }
        }
        self.game = game;
        self.meta.phases.truncate(n - 1);
        self.meta.status = Status::Active;
        self.save()
    }

    /// Sets up a position by hand.
    pub fn set_position(&mut self, user: &str, edit: &PositionEdit) -> Result<(), String> {
        self.require_sandbox(user)?;
        let map = self.game.shared_map();
        let power = |key: &str| self.power(key).ok_or_else(|| format!("there is no power {key}"));
        let mut units = Vec::new();
        for placed in &edit.units {
            let (t, place) = placed.unit.split_once(' ').ok_or_else(|| format!("{}?", placed.unit))?;
            units.push(Unit {
                power: power(&placed.power)?,
                unit_type: UnitType::from_name(t).ok_or_else(|| format!("{}: army or fleet?", placed.unit))?,
                location: map.location(place).ok_or_else(|| format!("there is no {place}"))?,
            });
        }
        let mut centers = BTreeMap::new();
        for (center, owner) in &edit.centers {
            let p = map.lookup(center).ok_or_else(|| format!("there is no {center}"))?;
            centers.insert(p, power(owner)?);
        }
        if !(1..=9999).contains(&edit.year) {
            return Err("pick a year from 1 to 9999".into());
        }
        let phase = Phase {
            year: edit.year,
            season: edit.season,
            kind: match edit.season {
                Season::Winter => PhaseKind::Adjustment,
                _ => PhaseKind::Movement,
            },
        };
        self.game.set_position(phase, units, centers)?;
        self.meta.status = Status::Active;
        self.save()
    }

    pub fn phase_dir(&self, index: usize) -> Option<PathBuf> {
        let entry = self.meta.phases.get(index.checked_sub(1)?)?;
        Some(self.dir.join("phases").join(&entry.dir))
    }

    pub fn view(&self, user: Option<&str>) -> GameView {
        let game = &self.game;
        let map = game.map();
        let n = |t: dorkplomacy_engine::UnitType, l| format!("{t} {}", map.display(l));
        let active = self.meta.status == Status::Active;
        // Whether a power is ready is private: a player sees only their own.
        let mine = user.and_then(|u| self.power_of(u));
        let powers = map
            .powers()
            .map(|p| {
                let info = map.power(p);
                PowerView {
                    key: info.key.clone(),
                    name: info.name.clone(),
                    color: info.color.clone(),
                    player: self.meta.players.get(&info.key).cloned(),
                    centers: game.center_count(p),
                    units: game.unit_count(p),
                    ready: (self.meta.sandbox || mine == Some(p)) && self.meta.ready.contains(&info.key),
                    needs_orders: active && game.has_orders_to_give(p),
                    adjustment: if game.phase.kind == PhaseKind::Adjustment {
                        game.adjustment(p)
                    } else {
                        0
                    },
                    neutral: info.neutral,
                }
            })
            .collect();
        let mut units: Vec<UnitView> = game
            .units
            .values()
            .map(|u| UnitView {
                power: map.power(u.power).key.clone(),
                unit: n(u.unit_type, u.location),
                province: map.abbr(u.location.province).to_string(),
                retreating: false,
                retreats: Vec::new(),
            })
            .collect();
        units.extend(game.dislodged.values().map(|r| UnitView {
            power: map.power(r.unit.power).key.clone(),
            unit: n(r.unit.unit_type, r.unit.location),
            province: map.abbr(r.unit.location.province).to_string(),
            retreating: true,
            retreats: r.options.iter().map(|&l| map.display(l)).collect(),
        }));
        let territories = map
            .definition()
            .territories
            .iter()
            .filter_map(|(key, t)| {
                let loc = map.location(key)?;
                let province = map.province(loc.province);
                Some(TerritoryView {
                    key: key.clone(),
                    place: map.display(loc),
                    province: province.abbr.clone(),
                    name: province.name.clone(),
                    kind: match (t.kind, province.terrain) {
                        (TerritoryType::Sea, _) => "sea",
                        (_, Terrain::Inland) => "land",
                        _ => "coast",
                    },
                    supply_center: province.supply_center,
                    coast: t.parent.is_some(),
                    x: t.pos.map(|p| p.x),
                    y: t.pos.map(|p| p.y),
                })
            })
            .collect();
        GameView {
            id: self.meta.id.clone(),
            name: self.meta.name.clone(),
            variant: self.meta.variant.clone(),
            variant_name: map.name().to_string(),
            gm: self.meta.gm.clone(),
            status: self.meta.status,
            is_gm: user == Some(self.meta.gm.as_str()),
            my_power: user.and_then(|u| self.power_of(u)).map(|p| self.key(p).to_string()),
            phase: PhaseView {
                year: game.phase.year,
                season: game.phase.season,
                kind: game.phase.kind,
                label: phase_label(game.phase),
            },
            winner: game.winner.map(|p| self.key(p).to_string()),
            victory_centers: map.victory_centers(),
            powers,
            units,
            centers: game
                .centers
                .iter()
                .map(|(&c, &p)| (map.abbr(c).to_string(), self.key(p).to_string()))
                .collect(),
            phases: self.meta.phases.clone(),
            territories,
            unit_radius: self.renderer.style().unit_radius,
            sandbox: self.meta.sandbox,
            deadline: self.meta.deadline,
            settings: self.meta.settings.clone(),
            settings_text: self.meta.settings.describe(),
            paused: self.meta.paused,
            missing: if active {
                self.missing().into_iter().map(|p| self.key(p).to_string()).collect()
            } else {
                Vec::new()
            },
        }
    }

    /// A short line for game lists.
    pub fn summary(&self, user: Option<&str>) -> GameSummary {
        let map = self.game.map();
        GameSummary {
            id: self.meta.id.clone(),
            name: self.meta.name.clone(),
            variant_name: map.name().to_string(),
            gm: self.meta.gm.clone(),
            status: self.meta.status,
            phase: phase_label(self.game.phase),
            players: self.meta.players.clone(),
            open_powers: map
                .playable_powers()
                .map(|p| self.key(p).to_string())
                .filter(|k| !self.meta.players.contains_key(k))
                .collect(),
            my_power: user.and_then(|u| self.power_of(u)).map(|p| self.key(p).to_string()),
            waiting_on_me: user
                .and_then(|u| self.power_of(u))
                .is_some_and(|p| self.waiting_for().contains(&p) && !self.meta.ready.contains(self.key(p))),
            created: self.meta.created,
            sandbox: self.meta.sandbox,
            paused: self.meta.paused,
            deadline: self.meta.deadline,
        }
    }
}

#[derive(Clone, Debug, Serialize)]
pub struct GameSummary {
    pub id: String,
    pub name: String,
    pub variant_name: String,
    pub gm: String,
    pub status: Status,
    pub phase: String,
    pub players: BTreeMap<String, String>,
    pub open_powers: Vec<String>,
    pub my_power: Option<String>,
    pub waiting_on_me: bool,
    pub created: u64,
    pub sandbox: bool,
    pub paused: bool,
    pub deadline: Option<u64>,
}

#[derive(Clone, Debug, Serialize)]
pub struct GameView {
    pub id: String,
    pub name: String,
    pub variant: String,
    pub variant_name: String,
    pub gm: String,
    pub status: Status,
    pub is_gm: bool,
    pub my_power: Option<String>,
    pub phase: PhaseView,
    pub winner: Option<String>,
    pub victory_centers: usize,
    pub powers: Vec<PowerView>,
    pub units: Vec<UnitView>,
    /// Province to the power owning it.
    pub centers: BTreeMap<String, String>,
    pub phases: Vec<PhaseEntry>,
    pub territories: Vec<TerritoryView>,
    /// Size of unit symbols on the map, in map coordinates.
    pub unit_radius: f64,
    pub sandbox: bool,
    pub deadline: Option<u64>,
    pub settings: Settings,
    /// The settings in words.
    pub settings_text: Vec<String>,
    pub paused: bool,
    /// Powers whose players have sent no orders this phase.
    pub missing: Vec<String>,
}

#[derive(Clone, Debug, Serialize)]
pub struct PhaseView {
    pub year: u16,
    pub season: Season,
    pub kind: PhaseKind,
    pub label: String,
}

#[derive(Clone, Debug, Serialize)]
pub struct PowerView {
    pub key: String,
    pub name: String,
    pub color: Option<String>,
    pub player: Option<String>,
    pub centers: usize,
    pub units: usize,
    /// Private: outside a sandbox, only the viewer's own power can show as ready.
    pub ready: bool,
    pub needs_orders: bool,
    /// Builds (positive) or disbands (negative) due this winter.
    pub adjustment: i32,
    /// Nobody plays it: its units always hold.
    pub neutral: bool,
}

#[derive(Clone, Debug, Serialize)]
pub struct UnitView {
    pub power: String,
    /// "A Par", "F StP/sc".
    pub unit: String,
    pub province: String,
    /// Dislodged and waiting to retreat.
    pub retreating: bool,
    pub retreats: Vec<String>,
}

/// A territory as the browser needs it: names, and where it is drawn.
#[derive(Clone, Debug, Serialize)]
pub struct TerritoryView {
    /// The key in the variant file (and the id of its shape in map.svg).
    pub key: String,
    /// How orders write it: "Par", "Spa/nc".
    pub place: String,
    pub province: String,
    pub name: String,
    pub kind: &'static str,
    pub supply_center: bool,
    /// A coast of a province with several.
    pub coast: bool,
    pub x: Option<f64>,
    pub y: Option<f64>,
}

/// The province a unit is named by in `text`: "A Par", "Par", "F StP/sc",
/// "Build F Bre", or even a whole order ("A Par - Bur" finds Paris).
pub fn find_province(map: &dorkplomacy_engine::Map, text: &str) -> Option<dorkplomacy_engine::map::ProvinceId> {
    let words: Vec<&str> = text.split_whitespace().collect();
    (0..words.len()).find_map(|start| {
        (start + 1..=words.len())
            .rev()
            .find_map(|end| map.location(&words[start..end].join(" ")))
            .map(|l| l.province)
    })
}

/// Loads every game folder under `games`.
pub fn load_all(games: &Path) -> Vec<GameEntry> {
    let Ok(entries) = std::fs::read_dir(games) else {
        return Vec::new();
    };
    entries
        .filter_map(Result::ok)
        .filter(|e| e.path().join("meta.json").exists())
        .filter_map(|e| {
            GameEntry::load(&e.path())
                .inspect_err(|err| eprintln!("game {}: {err}", e.path().display()))
                .ok()
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_data() -> (PathBuf, PathBuf) {
        let root = std::env::temp_dir().join(format!("dork-games-{}", random_id(8)));
        let variants = root.join("variants");
        copy_dir(
            &Path::new(env!("CARGO_MANIFEST_DIR")).join("variants/standard"),
            &variants.join("standard"),
        )
        .unwrap();
        (root.join("games"), variants)
    }

    #[test]
    fn a_phase_is_processed_and_archived_when_everyone_is_ready() {
        let (games, variants) = temp_data();
        let mut g = GameEntry::create(&games, &variants, "standard", "Test game", "viktor").unwrap();
        g.join("viktor", "FRA").unwrap();
        g.join("anna", "GER").unwrap();
        assert!(g.join("anna", "ENG").is_err(), "one power each");
        assert!(g.submit("viktor", None, "A Par - Bur").is_err(), "not started");
        assert!(g.start("anna").is_err(), "only the GM starts");
        g.start("viktor").unwrap();

        let s = g
            .submit("viktor", None, "A Par - Bur\nA Mar S A Par - Bur\nA Mun - Bur")
            .unwrap();
        assert_eq!(s.accepted.len(), 2);
        assert_eq!(s.errors.len(), 1);
        assert!(!g.set_ready("viktor", true).unwrap(), "Germany isn't ready");
        let ready = |view: GameView| view.powers.iter().filter(|p| p.ready).map(|p| p.key.clone()).collect::<Vec<_>>();
        assert_eq!(ready(g.view(Some("viktor"))), ["FRA"], "you see your own readiness");
        assert!(ready(g.view(Some("anna"))).is_empty(), "but nobody else's");
        assert!(ready(g.view(None)).is_empty());
        assert!(g.submit("viktor", None, "A Par H").is_err(), "locked while ready");
        assert!(
            g.submit("viktor", Some("GER"), "A Mun H").is_err(),
            "only your own power"
        );
        g.submit("anna", None, "A Mun - Bur").unwrap();
        assert!(g.set_ready("anna", true).unwrap(), "everyone with a player is ready");

        assert_eq!(g.game.phase.season, Season::Fall);
        assert!(g.meta.ready.is_empty());
        let dir = g.phase_dir(1).unwrap();
        assert!(dir.ends_with("001_S1901M"));
        for file in [
            "submissions.jsonl",
            "before.json",
            "orders.txt",
            "results.json",
            "orders.svg",
        ] {
            assert!(dir.join(file).exists(), "{file}");
        }
        let before: Game = read_json(&dir.join("before.json")).unwrap();
        assert_eq!(before.orders_of(before.map().find_power("fra").unwrap()).len(), 2);
        let results: ResultsFile = read_json(&dir.join("results.json")).unwrap();
        assert!(
            results
                .results
                .iter()
                .any(|r| r.order == "A Mun - Bur" && r.result == "bounced")
        );
        let orders = std::fs::read_to_string(dir.join("orders.txt")).unwrap();
        assert!(
            orders.contains("France:\nA Mar S A Par - Bur\nA Par - Bur\n"),
            "{orders}"
        );

        // The game reloads from its folder.
        let again = GameEntry::load(&g.dir).unwrap();
        assert_eq!(again.game.phase, g.game.phase);
        assert_eq!(again.meta.phases.len(), 1);
        let view = again.view(Some("anna"));
        assert_eq!(view.my_power.as_deref(), Some("GER"));
        assert_eq!(view.units.len(), 22);

        // The GM can force the next phase.
        assert!(g.force_process("anna").is_err());
        g.force_process("viktor").unwrap();
        assert_eq!(g.meta.phases.len(), 2);
        std::fs::remove_dir_all(games.parent().unwrap()).unwrap();
    }

    fn settings(text: &[(&str, &str)]) -> Settings {
        let mut s = Settings::default();
        for (what, value) in text {
            s.set(what, value).unwrap();
        }
        s
    }

    #[test]
    fn missing_orders_move_the_deadline_then_the_phase_runs() {
        let (games, variants) = temp_data();
        let s = settings(&[("schedule", "24h"), ("missed", "extend 12h x2")]);
        let mut g = GameEntry::create_with(&games, &variants, "standard", "Grace", "viktor", s).unwrap();
        g.join("viktor", "FRA").unwrap();
        g.join("anna", "GER").unwrap();
        g.start("viktor").unwrap();
        // Anna sent some orders: she isn't missing; Viktor sent none.
        g.submit("anna", None, "A Mun - Bur").unwrap();
        assert_eq!(g.missing(), [g.power("FRA").unwrap()]);
        let late = g.meta.deadline.unwrap() + 1;
        assert!(g.process_if_overdue(late).unwrap());
        assert_eq!(g.meta.phases.len(), 0, "not processed: the deadline moved");
        assert_eq!(g.meta.deadline, Some(late + 12 * 3600));
        assert_eq!(g.meta.extensions, 1);
        assert!(g.process_if_overdue(late + 13 * 3600).unwrap());
        assert_eq!(g.meta.extensions, 2);
        let notice = g.meta.notices.last().unwrap();
        assert!(matches!(notice.kind, NoticeKind::Extended { count: 2, of: 2, .. }));
        assert_eq!(notice.missing, ["FRA"]);
        // Out of extensions: it runs.
        assert!(g.process_if_overdue(late + 26 * 3600).unwrap());
        assert_eq!(g.meta.phases.len(), 1);
        assert_eq!(g.meta.extensions, 0);
        std::fs::remove_dir_all(games.parent().unwrap()).unwrap();
    }

    #[test]
    fn a_paused_game_goes_on_when_everyone_is_ready_or_the_gm_resumes() {
        let (games, variants) = temp_data();
        let s = settings(&[("schedule", "every day 20:00"), ("missed", "pause"), ("early", "off")]);
        let mut g = GameEntry::create_with(&games, &variants, "standard", "Pause", "viktor", s).unwrap();
        g.join("viktor", "FRA").unwrap();
        g.join("anna", "GER").unwrap();
        g.start("viktor").unwrap();
        // Early off: everyone ready doesn't run the phase.
        g.submit("viktor", None, "A Par H").unwrap();
        g.submit("anna", None, "A Mun H").unwrap();
        assert!(!g.set_ready("viktor", true).unwrap());
        assert!(!g.set_ready("anna", true).unwrap());
        assert_eq!(g.meta.phases.len(), 0);
        let d = g.meta.deadline.unwrap();
        assert!(g.process_if_overdue(d).unwrap());
        assert_eq!(g.meta.phases.len(), 1, "nobody was missing");

        // Fall: Anna sends nothing, so the game pauses at the deadline.
        g.submit("viktor", None, "A Par H").unwrap();
        let d = g.meta.deadline.unwrap();
        assert!(g.process_if_overdue(d).unwrap());
        assert!(g.meta.paused && g.meta.deadline.is_none());
        assert!(matches!(g.meta.notices.last().unwrap().kind, NoticeKind::Paused));
        assert!(!g.process_if_overdue(d + 99_999).unwrap(), "no deadline while paused");
        assert!(g.resume("anna").is_err(), "only the GM resumes");
        g.resume("viktor").unwrap();
        assert!(!g.meta.paused && g.meta.deadline.is_some());

        // Paused again; this time everyone gets ready, which runs it (even
        // with early off).
        let d = g.meta.deadline.unwrap();
        g.process_if_overdue(d).unwrap();
        assert!(g.meta.paused);
        g.submit("anna", None, "A Mun H").unwrap();
        g.set_ready("viktor", true).unwrap();
        assert!(g.set_ready("anna", true).unwrap());
        assert_eq!(g.meta.phases.len(), 2);
        assert!(!g.meta.paused);
        std::fs::remove_dir_all(games.parent().unwrap()).unwrap();
    }

    #[test]
    fn settings_change_during_the_game_and_full_games_start_themselves() {
        let (games, variants) = temp_data();
        let s = settings(&[("autostart", "on")]);
        let mut g = GameEntry::create_with(&games, &variants, "standard", "Auto", "viktor", s).unwrap();
        let powers: Vec<String> = g.game.map().playable_powers().map(|p| g.key(p).to_string()).collect();
        for (i, key) in powers.iter().enumerate() {
            assert_eq!(g.meta.status, Status::Forming);
            g.join(&format!("player{i}"), key).unwrap();
        }
        assert_eq!(g.meta.status, Status::Active, "the last join starts it");
        assert_eq!(g.meta.deadline, None);

        // A schedule set during the game applies to this phase straight away.
        assert!(
            g.set_settings("player0", settings(&[("schedule", "48h")])).is_err(),
            "GM only"
        );
        g.set_settings("viktor", settings(&[("schedule", "48h")])).unwrap();
        let d = g.meta.deadline.unwrap();
        assert!(d >= now() + 47 * 3600 && d <= now() + 48 * 3600);
        let stuck = Settings {
            early: false,
            ..Settings::default()
        };
        assert!(g.set_settings("viktor", stuck).is_err(), "no deadlines and no early");
        // Old games' "each phase gets" still loads.
        let mut meta = serde_json::to_value(&g.meta).unwrap();
        meta["settings"] = serde_json::json!({});
        meta["phase_length"] = serde_json::json!(3600);
        write_json(&g.dir.join("meta.json"), &meta).unwrap();
        let again = GameEntry::load(&g.dir).unwrap();
        assert_eq!(again.meta.settings.schedule, Schedule::Hours { seconds: 3600 });
        std::fs::remove_dir_all(games.parent().unwrap()).unwrap();
    }

    #[test]
    fn a_sandbox_orders_for_everyone_goes_back_and_is_set_up_by_hand() {
        let (games, variants) = temp_data();
        let art = variants.join("standard");
        let mut g = GameEntry::create_sandbox(&games, &art, "standard", "Lepanto", "viktor", None).unwrap();
        assert_eq!(g.meta.status, Status::Active, "ready at once");
        assert!(g.join("anna", "FRA").is_err());
        assert!(g.submit("viktor", None, "A Par - Bur").is_err(), "which power?");
        assert!(
            g.submit("anna", Some("FRA"), "A Par - Bur").is_err(),
            "not anna's sandbox"
        );
        assert!(g.set_ready("viktor", true).is_err());

        g.submit("viktor", Some("FRA"), "A Par - Bur").unwrap();
        g.submit("viktor", Some("GER"), "A Mun - Bur").unwrap();
        let all = g.sandbox_orders("viktor").unwrap();
        assert_eq!(all["FRA"].orders, ["A Par - Bur"]);
        assert_eq!(all["GER"].orders, ["A Mun - Bur"]);
        let overlay = g.renderer.overlay(&g.scene_for(None));
        assert_eq!(
            overlay.matches("class=\"move\"").count(),
            2,
            "everyone's orders are shown"
        );

        g.force_process("viktor").unwrap();
        g.submit("viktor", Some("ITA"), "A Ven - Tyr").unwrap();
        g.force_process("viktor").unwrap();
        assert_eq!(g.meta.phases.len(), 2);
        assert!(g.phase_dir(2).unwrap().exists());

        // Back to spring 1901, with the orders given then.
        g.rewind("viktor", 1).unwrap();
        assert_eq!(g.meta.phases.len(), 0);
        assert_eq!(g.game.phase.season, Season::Spring);
        assert_eq!(g.game.orders_of(g.power("GER").unwrap()), ["A Mun - Bur"]);
        assert!(!g.dir.join("phases").join("002_F1901M").exists());
        g.submit("viktor", Some("GER"), "A Mun H").unwrap();
        g.force_process("viktor").unwrap();
        assert!(g.game.units.values().any(|u| g.game.map().display(u.location) == "Bur"));

        // A position set up by hand.
        let edit: PositionEdit = serde_json::from_value(serde_json::json!({
            "year": 1905, "season": "Winter",
            "units": [{"power": "ENG", "unit": "F Nth"}, {"power": "RUS", "unit": "F StP/sc"}],
            "centers": {"Lon": "ENG", "Edi": "ENG", "Bel": "ENG", "StP": "RUS"}
        }))
        .unwrap();
        g.set_position("viktor", &edit).unwrap();
        assert_eq!(g.game.phase.kind, PhaseKind::Adjustment);
        assert_eq!(
            g.view(Some("viktor"))
                .powers
                .iter()
                .find(|p| p.key == "ENG")
                .unwrap()
                .adjustment,
            2
        );
        let bad: PositionEdit = serde_json::from_value(serde_json::json!({
            "year": 1905, "season": "Spring", "units": [{"power": "ENG", "unit": "A Nth"}]
        }))
        .unwrap();
        assert!(g.set_position("viktor", &bad).is_err(), "armies can't swim");

        // A sandbox can start from another game's position, without its orders.
        let mut real = GameEntry::create(&games, &variants, "standard", "Real", "anna").unwrap();
        real.join("anna", "FRA").unwrap();
        real.start("anna").unwrap();
        real.submit("anna", None, "A Par - Pic").unwrap();
        let start = real.position_at(0).unwrap();
        assert!(
            start.orders_of(real.power("FRA").unwrap()).is_empty(),
            "pending orders stay secret"
        );
        let copy =
            GameEntry::create_sandbox(&games, &real.variant_dir(), "standard", "Copy", "viktor", Some(start)).unwrap();
        assert_eq!(copy.game.units.len(), 22);
        assert!(GameEntry::load(&copy.dir).unwrap().meta.sandbox);
        std::fs::remove_dir_all(games.parent().unwrap()).unwrap();
    }
}
