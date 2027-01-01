//! What the bot does for each command, and what it posts on its own. These
//! only produce [`Post`]s; `mod.rs` sends them, so everything here can be
//! tested without Discord.

use std::collections::BTreeMap;
use std::fmt::Write as _;
use std::sync::Arc;

use dorkplomacy_engine::game::PhaseKind;
use dorkplomacy_engine::{Power, Submission};
use dorkplomacy_render::Scene;
use tokio::sync::Mutex;

use super::png::svg_to_png;
use super::{Bot, ChannelLink, Dest, File, Links, Post, Posted};
use crate::game::settings::{NotifyPrefs, Via, duration_text, parse_duration, parse_reminders, reminders_text};
use crate::game::{GameEntry, NoticeKind, ResultsFile, Status, phase_label};
use crate::storage::Accounts;
use crate::storage::{now, read_json};

/// Who sent a command.
pub struct Caller {
    /// Discord user id.
    pub id: String,
    /// Discord user name.
    pub name: String,
}

/// Where a command was sent.
pub struct Place {
    pub channel: String,
    /// A direct message to the bot.
    pub dm: bool,
}

/// The bot's answer to a command.
#[derive(Debug, Default)]
pub struct Response {
    /// Posted where the command was given.
    pub here: Vec<Post>,
    /// Sent to the caller privately.
    pub dm: Vec<Post>,
    /// Sent to other people.
    pub others: Vec<(Dest, Post)>,
    /// Delete the command (orders posted where everyone can see them).
    pub delete: bool,
}

impl Response {
    fn text(text: impl Into<String>) -> Response {
        Response {
            here: vec![Post::text(text)],
            ..Response::default()
        }
    }
}

type Reply = Result<Response, String>;

/// The game a command is about.
struct Target {
    id: String,
    game: Arc<Mutex<GameEntry>>,
    /// Set in a power's orders channel.
    power: Option<String>,
    /// Only the caller (or one power's player) sees this place.
    private: bool,
}

/// A map to draw: file name and SVG.
struct Picture(String, String);

async fn draw(pictures: Vec<Picture>) -> Vec<File> {
    let mut files = Vec::new();
    for Picture(name, svg) in pictures {
        match tokio::task::spawn_blocking(move || svg_to_png(&svg)).await {
            Ok(Ok(data)) => files.push(File { name, data }),
            Ok(Err(e)) => eprintln!("Discord: can't draw {name}: {e}"),
            Err(e) => eprintln!("Discord: can't draw {name}: {e}"),
        }
    }
    files
}

/// "<t:1700000000:f> (<t:1700000000:R>)": shown in each reader's time zone.
fn when(time: u64) -> String {
    format!("<t:{time}:f> (<t:{time}:R>)")
}

/// Orders as typed in Discord, without the ``` of a code block.
fn strip_code_block(text: &str) -> String {
    text.lines()
        .map(|l| l.trim())
        .filter(|l| !l.starts_with("```"))
        .collect::<Vec<_>>()
        .join("\n")
}

/// The power named by a key or a name.
fn power_key(g: &GameEntry, name: &str) -> Result<String, String> {
    let map = g.game.map();
    let power = map
        .find_power(name)
        .ok_or_else(|| format!("there is no power \"{name}\" (the powers: {})", power_names(g)))?;
    Ok(g.key(power).to_string())
}

fn power_names(g: &GameEntry) -> String {
    let map = g.game.map();
    map.playable_powers()
        .map(|p| map.power_name(p).to_string())
        .collect::<Vec<_>>()
        .join(", ")
}

/// What a power still has to order this phase, one thing per line; empty if
/// nothing. Builds it has no room for don't count.
fn empty_orders(g: &GameEntry, power: Power) -> String {
    let game = &g.game;
    let mut text = String::new();
    let units = game.unordered_units(power);
    if !units.is_empty() {
        let _ = writeln!(text, "Still without orders: {}", units.join(", "));
    }
    if game.phase.kind == PhaseKind::Adjustment {
        let due = game.adjustment(power);
        let ordered = game.orders_of(power).len();
        if due > 0 {
            let left = (due as usize)
                .min(game.build_sites(power).len())
                .saturating_sub(ordered);
            if left > 0 {
                let _ = writeln!(text, "Builds left: {left} (unused builds are waived)");
            }
        } else {
            let left = (due.unsigned_abs() as usize).saturating_sub(ordered);
            if left > 0 {
                let _ = writeln!(text, "Disbands still needed: {left}");
            }
        }
    }
    text
}

/// `n` as a whole percentage of `of`.
fn percent(n: usize, of: usize) -> usize {
    (n * 100 + of.max(1) / 2) / of.max(1)
}

/// The race to win, a line each: what a win takes; each power's supply
/// centers, how far that is toward a win and whether it holds the centers a
/// win needs (Rinascimento: Rome); and in winter the builds (positive) or
/// disbands (negative) due. Most centers first; powers out of the game are
/// named at the end.
fn standings_text(g: &GameEntry) -> String {
    let game = &g.game;
    let map = game.map();
    let need = map.victory_centers();
    let total = map.supply_centers().count();
    let required = map.victory_requires();
    let center_name = |c| map.province(c).name.as_str();
    let mut text = format!("To win: {need} of {total} supply centers ({}%)", percent(need, total));
    for &c in required {
        let _ = write!(text, ", including {}", center_name(c));
        match game.centers.get(&c) {
            Some(&p) if !map.is_neutral(p) => {}
            Some(&p) => {
                let _ = write!(text, " (held by {})", map.power_name(p));
            }
            None => text.push_str(" (held by nobody)"),
        }
    }
    let winter = game.phase.kind == PhaseKind::Adjustment;
    let mut powers: Vec<Power> = map.playable_powers().collect();
    powers.sort_by_key(|&p| std::cmp::Reverse(game.center_count(p)));
    let mut out = Vec::new();
    for p in powers {
        let (centers, units) = (game.center_count(p), game.unit_count(p));
        if centers == 0 && units == 0 {
            out.push(map.power_name(p));
            continue;
        }
        let _ = write!(
            text,
            "\n**{}**: {centers} centers ({}% of a win) · {units} units",
            map.power_name(p),
            percent(centers, need)
        );
        for &c in required {
            if game.centers.get(&c) == Some(&p) {
                let _ = write!(text, " · holds {}", center_name(c));
            }
        }
        if winter {
            match game.adjustment(p) {
                0 => text.push_str(" · 0"),
                due => {
                    let _ = write!(text, " · **{due:+}**");
                    let room = game.build_sites(p).len();
                    if due > 0 && room < due as usize {
                        let _ = write!(text, " (room for {room})");
                    }
                }
            }
        }
    }
    if !out.is_empty() {
        let _ = write!(text, "\nOut of the game: {}", out.join(", "));
    }
    if winter {
        text.push_str("\nThis winter: + builds, - disbands");
    }
    text
}

/// A reminder, for a DM: `what` is due and the player's `missing` orders.
fn reminder_text(game: &str, what: &str, missing: &str, prefix: &str) -> String {
    format!("⏰ **{game}**: {what}.\n{missing}Send me your orders with `{prefix}order`.")
}

/// A power's orders for the phase, and what it still has to order.
fn orders_text(g: &GameEntry, power: Power) -> String {
    let game = &g.game;
    let mut text = format!(
        "**{}'s orders for {}:**\n",
        game.power_name(power),
        phase_label(game.phase)
    );
    let orders = game.orders_of(power);
    if orders.is_empty() {
        text.push_str("(none yet)\n");
    } else {
        let _ = writeln!(text, "```\n{}\n```", orders.join("\n"));
    }
    text.push_str(&empty_orders(g, power));
    if g.meta.ready.contains(g.key(power)) {
        text.push_str("✅ Marked ready.\n");
    }
    text
}

fn submission_text(submission: &Submission) -> String {
    let mut text = String::new();
    for a in &submission.accepted {
        let _ = writeln!(text, "✅ {}", a.order);
    }
    for e in &submission.errors {
        let _ = writeln!(text, "❌ `{}`: {}", e.text.trim(), e.message);
    }
    text
}

/// The results of a processed phase, power by power.
fn results_text(g: &GameEntry, results: &ResultsFile) -> String {
    let map = g.game.map();
    let mut text = format!("📜 **{}: {}**\n", g.meta.name, results.label);
    let mut last = None;
    for r in &results.results {
        if last != Some(&r.power) {
            let name = g.power(&r.power).map_or(r.power.as_str(), |p| map.power_name(p));
            let _ = writeln!(text, "__{name}__");
            last = Some(&r.power);
        }
        match r.result.as_str() {
            "moves" | "ok" => {
                let _ = writeln!(text, "{}", r.order);
            }
            result => {
                let _ = writeln!(text, "{} *({result})*", r.order);
            }
        }
    }
    text
}

/// The map before phase `n` (1-based) with its orders and how they went.
fn phase_picture(g: &GameEntry, n: usize) -> Result<Picture, String> {
    let before = g.position_at(n)?;
    let mut after = before.clone();
    let report = after.process().map_err(|e| e.to_string())?.clone();
    let svg = g.renderer.raster_svg(&Scene::report(&before, &report));
    Ok(Picture(format!("{}_orders.png", g.meta.phases[n - 1].dir), svg))
}

fn current_picture(g: &GameEntry, user: Option<&str>) -> Picture {
    let svg = g.renderer.raster_svg(&g.scene_for(user));
    Picture(
        format!("{}_{}.png", g.meta.id, phase_label(g.game.phase).replace(' ', "_")),
        svg,
    )
}

/// Players who have orders to give this phase, ready or not: (power name,
/// user). Who is ready is private, so anything posted where others can see
/// it names all of them.
fn ordering(g: &GameEntry) -> Vec<(String, String)> {
    g.waiting_for()
        .into_iter()
        .filter_map(|p| {
            let user = g.meta.players.get(g.key(p))?;
            Some((g.game.power_name(p).to_string(), user.clone()))
        })
        .collect()
}

/// Of those, the players with empty orders, and what is missing: only ever
/// told to themselves. Someone who marked their orders ready meant them so.
fn unfinished(g: &GameEntry) -> BTreeMap<String, String> {
    g.waiting_for()
        .into_iter()
        .filter(|&p| !g.meta.ready.contains(g.key(p)))
        .filter_map(|p| {
            let missing = empty_orders(g, p);
            let user = g.meta.players.get(g.key(p))?;
            (!missing.is_empty()).then(|| (user.clone(), missing))
        })
        .collect()
}

/// `<#123>` mentions in `text`: the channel ids, and the text without them.
fn channel_mentions(text: &str) -> (Vec<String>, String) {
    let mut ids = Vec::new();
    let mut rest = Vec::new();
    for word in text.split_whitespace() {
        match word.strip_prefix("<#").and_then(|w| w.strip_suffix('>')) {
            Some(id) if !id.is_empty() && id.chars().all(|c| c.is_ascii_digit()) => ids.push(id.to_string()),
            _ => rest.push(word),
        }
    }
    (ids, rest.join(" "))
}

/// Drops every channel link of a deleted game.
fn forget_game(links: &mut Links, id: &str) {
    links.games.remove(id);
    links.channels.retain(|_, l| l.game != id);
    links.current.retain(|_, g| g != id);
}

/// The game's settings for a Discord message.
fn settings_text(g: &GameEntry) -> String {
    let mut text = String::new();
    for line in g.meta.settings.describe() {
        let _ = writeln!(text, "• {line}");
    }
    match &g.meta.settings.discord_channel {
        Some(c) => {
            let _ = writeln!(text, "• Results and maps are posted in <#{c}>");
        }
        None => text.push_str("• Results and maps aren't posted in Discord\n"),
    }
    text
}

/// Who to tell something: players to name in the channel (mentioned if
/// they want to be) and Discord users to DM. `wants` says whether a player
/// wants this kind of message at all.
struct Audience {
    channel: Vec<String>,
    dm: Vec<String>,
}

fn audience(
    accounts: &Accounts,
    game: &str,
    players: &[(String, String)],
    wants: impl Fn(&NotifyPrefs) -> bool,
) -> Audience {
    let mut out = Audience {
        channel: Vec::new(),
        dm: Vec::new(),
    };
    for (power, user) in players {
        let prefs = accounts.notify_of(user);
        let discord = accounts.discord_of(user);
        let wanted = wants(&prefs) && !prefs.muted(game);
        match discord {
            Some(id) if wanted && prefs.via.channel() => out.channel.push(format!("<@{id}> ({power})")),
            _ if prefs.via.channel() || !wanted => out.channel.push(format!("{user} ({power})")),
            _ => {}
        }
        if let (Some(id), true) = (discord, wanted && prefs.via.dm()) {
            out.dm.push(id.to_string());
        }
    }
    out
}

impl Bot {
    /// Runs a command (`input` is the message without the prefix). Returns
    /// `None` for messages that aren't meant for the bot.
    pub async fn command(&self, caller: &Caller, place: &Place, input: &str) -> Option<Response> {
        let input = input.trim_start();
        let (name, rest) = input.split_once(char::is_whitespace).unwrap_or((input, ""));
        if !name.starts_with(|c: char| c.is_ascii_alphabetic()) {
            return None;
        }
        let rest = rest.trim();
        let reply = match name.to_lowercase().as_str() {
            "help" => Ok(Response::text(self.help())),
            "link" => self.link(caller, rest).await,
            "web" | "view_gui" => self.web(caller, place).await,
            "games" => self.games(caller).await,
            "use" => self.use_game(caller, rest).await,
            "newgame" | "create_game" => self.new_game(caller, place, rest).await,
            "game" => self.main_channel(caller, place, rest).await,
            "orderchannel" => self.orders_channel(caller, place, rest).await,
            "join" => self.join(caller, place, rest).await,
            "leave" => self.leave(caller, place).await,
            "start" => self.start(caller, place).await,
            "order" => self.order(caller, place, rest).await,
            "remove" | "remove_order" => self.remove(caller, place, rest).await,
            "clear" | "remove_all" => self.remove(caller, place, "all").await,
            "orders" | "view_orders" => self.orders(caller, place).await,
            "map" | "view_map" | "view_current" => self.map(caller, place, rest).await,
            "status" => self.status(caller, place).await,
            "centers" | "sc" | "scores" | "standings" => self.centers(caller, place).await,
            "ready" => self.ready(caller, place, true).await,
            "unready" => self.ready(caller, place, false).await,
            "process" | "adjudicate" => self.process(caller, place).await,
            "remind" | "ping_players" => self.remind(caller, place).await,
            "deadline" => self.deadline(caller, place, rest).await,
            "settings" => self.settings(caller, place).await,
            "set" => self.set(caller, place, rest).await,
            "resume" | "unpause" => self.resume(caller, place).await,
            "deletegame" | "delete_game" => self.delete_game(caller, place, rest).await,
            "notify" | "notifications" => self.notify(caller, place, rest).await,
            other if place.dm => Err(format!(
                "I don't know `{}{other}`: try `{}help`",
                self.prefix, self.prefix
            )),
            _ => return None,
        };
        Some(reply.unwrap_or_else(|e| Response::text(format!("⚠️ {e}"))))
    }

    fn help(&self) -> String {
        let p = &self.prefix;
        format!(
            "**Dorkplomacy bot**\n\
             __Playing__ (orders go in a DM to me, or your orders channel)\n\
             `{p}order A Par - Bur` add or change orders: one per line, a new order for a unit replaces its old one; \
             full names work too (`{p}order A Paris - Burgundy`)\n\
             `{p}remove A Par` remove a unit's order (`{p}clear` removes all)\n\
             `{p}orders` your orders, and units still without one\n\
             `{p}ready` / `{p}unready` mark your orders final (no more reminders); the phase runs when everyone is ready\n\
             `{p}map` the map (in private: with your orders), `{p}map 3` the 3rd phase's orders and results\n\
             `{p}status` the phase, the deadline and who plays what, `{p}settings` the game's settings\n\
             `{p}centers` each power's supply centers, how close it is to winning, and in winter its builds (+) or disbands (-)\n\
             `{p}notify` how I tell you things: `{p}notify reminders 12h 1h` (or `off`, `default`: when I DM you \
             before a deadline if you have empty orders), \
             `{p}notify phase off` (no ping when a phase begins), `{p}notify alerts off` (deadline moved, game paused), \
             `{p}notify via dm` (or `channel`, `both`: where those pings go), `{p}notify game mute` (or `unmute`, `reminders 2h`: just this game)\n\
             __Games__\n\
             `{p}games` your games, `{p}use <id>` the game your DMs are about\n\
             `{p}join <power>`, `{p}leave` (before the start)\n\
             `{p}web` a login link for the website (click on the map to order)\n\
             `{p}link CODE` link your website account (the code is on the website's front page)\n\
             __Game master__\n\
             `{p}newgame <name>` a new game, played in this channel (`{p}newgame <map> <name> #channel` on another map, posting in another channel)\n\
             `{p}game <id>` post a game's results and maps in this channel (`{p}game off` to stop)\n\
             `{p}set ...` change the settings, before or during the game:\n\
             \u{a0} `{p}set channel #maps` · `{p}set schedule mon wed fri 20:00` · `{p}set schedule every 2d 20:00` · `{p}set schedule off`\n\
             \u{a0} `{p}set retreats 12h` (retreats and builds) · `{p}set minimum 12h` (shortest phase) · `{p}set timezone Europe/Stockholm`\n\
             \u{a0} `{p}set missed process|pause|extend 24h x2` (players who sent no orders) · `{p}set early off` (wait for the deadline)\n\
             \u{a0} `{p}set reminders 24h 6h 1h` (DMs to players with empty orders; `off` for none) · `{p}set autostart on` (start when every power has a player) · `{p}resume` a paused game\n\
             `{p}deletegame <id>` delete a game for everyone\n\
             `{p}orderchannel <power>` make this a power's private orders channel\n\
             `{p}start`, `{p}process` (without waiting for everyone), `{p}remind` (DM the players with empty orders now)\n\
             `{p}deadline 24h` this phase's deadline (`off` for none)\n\
             Units without orders hold."
        )
    }

    // ----- Accounts and games -------------------------------------------------------

    /// The caller's website account, if they have one.
    async fn existing_account(&self, caller: &Caller) -> Option<String> {
        self.state
            .accounts
            .lock()
            .await
            .by_discord(&caller.id)
            .map(str::to_string)
    }

    /// The caller's website account, made if they have none. The note says
    /// so when it is new.
    async fn account(&self, caller: &Caller) -> Result<(String, String), String> {
        let (user, new) = self.state.accounts.lock().await.for_discord(&caller.id, &caller.name)?;
        let note = if new {
            format!(
                "\n*(I made you the Dorkplomacy account **{user}**: `{}web` gets you a login link for the website. \
                 Already have an account there? Press \"Link Discord\" on its front page instead.)*",
                self.prefix
            )
        } else {
            String::new()
        };
        Ok((user, note))
    }

    async fn all_games(&self) -> Vec<Arc<Mutex<GameEntry>>> {
        self.state.games.lock().await.values().cloned().collect()
    }

    /// Unfinished games `user` plays in or runs: (id, name).
    async fn games_of(&self, user: &str) -> Vec<(String, String)> {
        let mut mine = Vec::new();
        for game in self.all_games().await {
            let g = game.lock().await;
            let involved = g.meta.gm == user || g.power_of(user).is_some();
            if involved && !g.meta.sandbox && g.meta.status != Status::Finished {
                mine.push((g.meta.id.clone(), g.meta.name.clone()));
            }
        }
        mine.sort();
        mine
    }

    async fn game_by_id(&self, id: &str) -> Result<Arc<Mutex<GameEntry>>, String> {
        let game = self.state.game(id).await.map_err(|e| e.message)?;
        if game.lock().await.meta.sandbox {
            return Err("that is a sandbox: those are played on the website".into());
        }
        Ok(game)
    }

    /// The game a command is about: the channel's game, else the one picked
    /// with `.use`, else the caller's only game.
    async fn target(&self, caller: &Caller, place: &Place) -> Result<Target, String> {
        let (link, current) = {
            let links = self.links.lock().await;
            (
                links.channels.get(&place.channel).cloned(),
                links.current.get(&caller.id).cloned(),
            )
        };
        if let Some(link) = link {
            return Ok(Target {
                game: self.game_by_id(&link.game).await?,
                id: link.game,
                private: link.power.is_some(),
                power: link.power,
            });
        }
        let id = match current {
            Some(id) if self.state.game(&id).await.is_ok() => id,
            _ => {
                let user = self.existing_account(caller).await;
                let mine = match &user {
                    Some(user) => self.games_of(user).await,
                    None => Vec::new(),
                };
                match mine.as_slice() {
                    [(id, _)] => id.clone(),
                    [] if place.dm => {
                        return Err(format!(
                            "you aren't in any game. `{0}games` lists games to join; a game master starts one with `{0}newgame <name>`",
                            self.prefix
                        ));
                    }
                    [] => {
                        return Err(format!(
                            "this channel isn't linked to a game (a game master links it with `{}game <id>`)",
                            self.prefix
                        ));
                    }
                    several => {
                        let list: Vec<String> = several.iter().map(|(id, name)| format!("`{id}` {name}")).collect();
                        return Err(format!(
                            "you are in several games: {}. Pick one with `{}use <id>`",
                            list.join(", "),
                            self.prefix
                        ));
                    }
                }
            }
        };
        Ok(Target {
            game: self.game_by_id(&id).await?,
            id,
            power: None,
            private: place.dm,
        })
    }

    fn game_url(&self, id: &str) -> String {
        match &self.public_url {
            Some(url) => format!("\nOn the website: <{url}/game.html?id={id}>"),
            None => String::new(),
        }
    }

    async fn link(&self, caller: &Caller, code: &str) -> Reply {
        if code.is_empty() {
            return Err(format!(
                "send `{}link CODE` with the code from the website's front page (\"Link Discord\")",
                self.prefix
            ));
        }
        let user = self
            .state
            .link_codes
            .lock()
            .await
            .redeem(code)
            .ok_or("that code is wrong or has expired: get a new one on the website")?;
        let replaced = self.state.accounts.lock().await.link_discord(&user, &caller.id)?;
        if let Some(old) = &replaced {
            for game in self.all_games().await {
                game.lock().await.rename_user(old, &user)?;
            }
        }
        let mut text = format!("🔗 Linked: you are **{user}** here and on the website.");
        if let Some(old) = replaced {
            let _ = write!(text, " Your games as {old} are now {user}'s.");
        }
        Ok(Response {
            delete: true,
            ..Response::text(text)
        })
    }

    async fn web(&self, caller: &Caller, place: &Place) -> Reply {
        let url = self
            .public_url
            .clone()
            .ok_or("the server's web address isn't set (DORK_PUBLIC_URL), so I can't send a login link")?;
        let (user, _) = self.account(caller).await?;
        let token = self.state.login_links.lock().await.issue(&user, 32, 10 * 60);
        let game = match self.target(caller, place).await {
            Ok(t) => format!("?game={}", t.id),
            Err(_) => String::new(),
        };
        let link = format!(
            "Your login link for the website, as **{user}** (it works once, for 10 minutes):\n<{url}/discord-login/{token}{game}>"
        );
        Ok(Response {
            here: if place.dm {
                Vec::new()
            } else {
                vec![Post::text("📬 Sent you a login link.")]
            },
            dm: vec![Post::text(link)],
            delete: false,
            ..Response::default()
        })
    }

    async fn games(&self, caller: &Caller) -> Reply {
        let user = self.existing_account(caller).await;
        let mut mine = String::new();
        let mut open = String::new();
        for game in self.all_games().await {
            let g = game.lock().await;
            if g.meta.sandbox {
                continue;
            }
            let id = &g.meta.id;
            let phase = match g.meta.status {
                Status::Forming => "waiting for players".to_string(),
                Status::Active => phase_label(g.game.phase),
                Status::Finished => "finished".to_string(),
            };
            match user.as_deref().and_then(|u| g.power_of(u).map(|p| (u, p))) {
                Some((u, power)) => {
                    let todo = if g.summary(Some(u)).waiting_on_me {
                        " · **orders needed**"
                    } else {
                        ""
                    };
                    let _ = writeln!(
                        mine,
                        "`{id}` {} · {} · {phase}{todo}",
                        g.meta.name,
                        g.game.power_name(power)
                    );
                }
                None if user.as_deref() == Some(g.meta.gm.as_str()) => {
                    let _ = writeln!(mine, "`{id}` {} · game master · {phase}", g.meta.name);
                }
                None if g.meta.status != Status::Finished => {
                    let map = g.game.map();
                    let free: Vec<&str> = map
                        .playable_powers()
                        .filter(|&p| !g.meta.players.contains_key(g.key(p)))
                        .map(|p| map.power_name(p))
                        .collect();
                    if !free.is_empty() {
                        let _ = writeln!(open, "`{id}` {} · {phase} · open: {}", g.meta.name, free.join(", "));
                    }
                }
                None => {}
            }
        }
        let mut text = String::new();
        if !mine.is_empty() {
            let _ = write!(text, "**Your games**\n{mine}");
        }
        if !open.is_empty() {
            let _ = write!(
                text,
                "**Games with open powers** (`{}join <power>` in the game's channel, or `{}use <id>` first)\n{open}",
                self.prefix, self.prefix
            );
        }
        if text.is_empty() {
            text = format!(
                "There are no games yet: start one with `{}newgame <name>`.",
                self.prefix
            );
        }
        Ok(Response::text(text))
    }

    async fn use_game(&self, caller: &Caller, id: &str) -> Reply {
        let game = self.game_by_id(id).await?;
        let name = game.lock().await.meta.name.clone();
        let mut links = self.links.lock().await;
        links.current.insert(caller.id.clone(), id.to_string());
        self.save(&links);
        Ok(Response::text(format!("Your DMs to me are now about **{name}**.")))
    }

    /// Makes `channel` the main channel of game `id`, moving it from any
    /// channel it had before.
    fn set_main_channel(&self, links: &mut Links, id: &str, channel: &str, g: &GameEntry) {
        if let Some(old) = links.channels.remove(channel)
            && old.power.is_none()
        {
            links.games.remove(&old.game);
        }
        if let Some(old) = links.games.get(id) {
            links.channels.remove(&old.channel);
        }
        links.channels.insert(
            channel.to_string(),
            ChannelLink {
                game: id.to_string(),
                power: None,
            },
        );
        links.games.insert(
            id.to_string(),
            Posted {
                channel: channel.to_string(),
                phases: g.meta.phases.len(),
                status: g.meta.status,
                deadline: None,
                deadline_set: 0,
                sent: Default::default(),
                notices: g.meta.notices.last().map_or(0, |n| n.n),
                from_settings: true,
            },
        );
        self.save(links);
    }

    async fn new_game(&self, caller: &Caller, place: &Place, name: &str) -> Reply {
        if place.dm {
            return Err("start a game in the server channel where it will be played".into());
        }
        // `#maps` anywhere: post there instead of here.
        let (channels, name) = channel_mentions(name);
        let name = name.as_str();
        let channel = channels.into_iter().next().unwrap_or_else(|| place.channel.clone());
        let variants = self.state.variants();
        let all = crate::variant::list(&variants);
        let Some(default) = all.iter().find(|v| v.id == "standard").or(all.first()) else {
            return Err("the server has no variants".into());
        };
        if name.is_empty() {
            let ids: Vec<&str> = all.iter().map(|v| v.id.as_str()).collect();
            return Err(format!(
                "give the game a name: `{p}newgame Spring Offensive`, or to play another map \
                 `{p}newgame {} Spring Offensive` (the maps: {})",
                all.iter().find(|v| v.id != default.id).unwrap_or(default).id,
                ids.join(", "),
                p = self.prefix,
            ));
        }
        // `.newgame rinascimento Spring Offensive`: a first word naming a
        // variant picks it (unless it's the whole name).
        let (first, rest) = name
            .split_once(char::is_whitespace)
            .map_or((name, ""), |(a, b)| (a, b.trim()));
        let named = all
            .iter()
            .find(|v| v.id.eq_ignore_ascii_case(first) || v.name.eq_ignore_ascii_case(first));
        let (variant, name) = match named {
            Some(v) if !rest.is_empty() => (v, rest),
            _ => (default, name),
        };
        let (user, note) = self.account(caller).await?;
        let settings = crate::game::Settings {
            discord_channel: Some(channel.clone()),
            ..Default::default()
        };
        let entry = GameEntry::create_with(
            &self.state.data.join("games"),
            &variants,
            &variant.id,
            name,
            &user,
            settings,
        )?;
        let id = entry.meta.id.clone();
        let posted = if channel == place.channel {
            "here".to_string()
        } else {
            format!("in <#{channel}>")
        };
        let text = format!(
            "🎲 New game **{}** (`{id}`) on {}, with {user} as game master. Results and maps will be posted {posted}.\n\
             Join with `{p}join <power>`: {}. The game master starts it with `{p}start`.\n\
             **Settings** (the game master changes them with `{p}set`, see `{p}help`):\n{}{}{note}",
            entry.meta.name,
            variant.name,
            power_names(&entry),
            settings_text(&entry),
            self.game_url(&id),
            p = self.prefix,
        );
        {
            let mut links = self.links.lock().await;
            self.set_main_channel(&mut links, &id, &channel, &entry);
        }
        self.state.games.lock().await.insert(id, Arc::new(Mutex::new(entry)));
        Ok(Response::text(text))
    }

    async fn main_channel(&self, caller: &Caller, place: &Place, arg: &str) -> Reply {
        if place.dm {
            return Err("use this in the server channel where the game should be posted".into());
        }
        let link = self.links.lock().await.channels.get(&place.channel).cloned();
        if arg.is_empty() {
            let Some(link) = link else {
                return Ok(Response::text(format!(
                    "This channel isn't linked to a game. A game master links it with `{}game <id>`.",
                    self.prefix
                )));
            };
            let g = self.game_by_id(&link.game).await?;
            let g = g.lock().await;
            let what = match &link.power {
                Some(key) => format!(
                    "{}'s orders channel",
                    power_key(&g, key)
                        .ok()
                        .and_then(|k| g.power(&k))
                        .map_or(key.as_str(), |p| g.game.power_name(p))
                ),
                None => "the main channel".to_string(),
            };
            return Ok(Response::text(format!(
                "This is {what} of **{}** (`{}`).{}",
                g.meta.name,
                link.game,
                self.game_url(&link.game)
            )));
        }
        let user = self
            .existing_account(caller)
            .await
            .ok_or("only the game master can do that")?;
        if arg.eq_ignore_ascii_case("off") {
            let link = link.ok_or("this channel isn't linked to a game")?;
            let game = self.game_by_id(&link.game).await?;
            let mut g = game.lock().await;
            if g.meta.gm != user {
                return Err("only the game master can do that".into());
            }
            if link.power.is_none() {
                g.set_discord_channel(None)?;
            }
            let mut links = self.links.lock().await;
            links.channels.remove(&place.channel);
            if link.power.is_none() {
                links.games.remove(&link.game);
            }
            self.save(&links);
            return Ok(Response::text("This channel is no longer linked to the game."));
        }
        let game = self.game_by_id(arg).await?;
        let mut g = game.lock().await;
        if g.meta.gm != user {
            return Err("only the game master can do that".into());
        }
        g.set_discord_channel(Some(place.channel.clone()))?;
        let mut links = self.links.lock().await;
        self.set_main_channel(&mut links, arg, &place.channel, &g);
        Ok(Response::text(format!(
            "📌 **{}**'s results and maps will be posted here.{}",
            g.meta.name,
            self.game_url(arg)
        )))
    }

    async fn orders_channel(&self, caller: &Caller, place: &Place, arg: &str) -> Reply {
        if place.dm {
            return Err("use this in a private server channel for that power's player".into());
        }
        let link = self.links.lock().await.channels.get(&place.channel).cloned();
        if let Some(ChannelLink { power: None, .. }) = link {
            return Err(
                "this is the game's main channel, which everyone sees: make a private channel for each power".into(),
            );
        }
        if arg.is_empty() {
            return Err(format!("say which power: `{}orderchannel France`", self.prefix));
        }
        let target = self.target(caller, place).await?;
        let g = target.game.lock().await;
        let user = self.existing_account(caller).await;
        if user.as_deref() != Some(g.meta.gm.as_str()) {
            return Err("only the game master can do that".into());
        }
        let mut links = self.links.lock().await;
        if arg.eq_ignore_ascii_case("off") {
            links.channels.remove(&place.channel);
            self.save(&links);
            return Ok(Response::text("This channel is no longer an orders channel."));
        }
        let key = power_key(&g, arg)?;
        let power = g.power(&key).expect("just found");
        links.channels.insert(
            place.channel.clone(),
            ChannelLink {
                game: target.id.clone(),
                power: Some(key),
            },
        );
        self.save(&links);
        Ok(Response::text(format!(
            "🔒 This is now **{}**'s orders channel in **{}**: its player orders here with `{}order`. \
             Make sure only they (and I) can see it.",
            g.game.power_name(power),
            g.meta.name,
            self.prefix
        )))
    }

    async fn join(&self, caller: &Caller, place: &Place, arg: &str) -> Reply {
        let target = self.target(caller, place).await?;
        let (user, note) = self.account(caller).await?;
        let mut g = target.game.lock().await;
        let key = match (&target.power, arg) {
            (_, arg) if !arg.is_empty() => power_key(&g, arg)?,
            (Some(key), _) => key.clone(),
            (None, _) => {
                return Err(format!(
                    "say which power: `{}join <power>` ({})",
                    self.prefix,
                    power_names(&g)
                ));
            }
        };
        g.join(&user, &key)?;
        let power = g.power(&key).expect("joined");
        Ok(Response::text(format!(
            "🤝 {user} plays **{}** in **{}**.{note}",
            g.game.power_name(power),
            g.meta.name
        )))
    }

    async fn leave(&self, caller: &Caller, place: &Place) -> Reply {
        let target = self.target(caller, place).await?;
        let user = self
            .existing_account(caller)
            .await
            .ok_or("you are not playing in this game")?;
        target.game.lock().await.leave(&user)?;
        Ok(Response::text(format!("👋 {user} left the game.")))
    }

    async fn start(&self, caller: &Caller, place: &Place) -> Reply {
        let target = self.target(caller, place).await?;
        let user = self
            .existing_account(caller)
            .await
            .ok_or("only the game master can do that")?;
        let settings = {
            let mut g = target.game.lock().await;
            g.start(&user)?;
            settings_text(&g)
        };
        self.state.changed.notify_one();
        Ok(Response::text(format!(
            "▶️ Started! Send me your orders with `{}order` (in a DM).\n{settings}",
            self.prefix
        )))
    }

    // ----- Orders -------------------------------------------------------------------

    /// Refuses to show or take orders where everyone can see them.
    fn keep_private(&self, target: &Target) -> Option<Response> {
        (!target.private).then(|| Response {
            delete: true,
            ..Response::text(format!(
                "🤫 Orders are secret: send them to me in a DM (or in your orders channel), not here. \
                 I deleted your message. `{}orders` shows yours privately.",
                self.prefix
            ))
        })
    }

    async fn order(&self, caller: &Caller, place: &Place, text: &str) -> Reply {
        let target = self.target(caller, place).await?;
        if let Some(refusal) = self.keep_private(&target) {
            return Ok(refusal);
        }
        let text = strip_code_block(text);
        if text.trim().is_empty() {
            return Err(format!(
                "put your orders after it, one per line: `{}order A Par - Bur`",
                self.prefix
            ));
        }
        let (user, note) = self.account(caller).await?;
        let mut g = target.game.lock().await;
        let submission = g.amend(&user, target.power.as_deref(), &text)?;
        let power = g.power_of(&user).expect("ordered");
        Ok(Response::text(format!(
            "{}\n{}{note}",
            submission_text(&submission),
            orders_text(&g, power)
        )))
    }

    async fn remove(&self, caller: &Caller, place: &Place, which: &str) -> Reply {
        let target = self.target(caller, place).await?;
        if let Some(refusal) = self.keep_private(&target) {
            return Ok(refusal);
        }
        if which.is_empty() {
            return Err(format!(
                "say which units: `{0}remove A Par, F Bre`, or `{0}clear` for all",
                self.prefix
            ));
        }
        let user = self
            .existing_account(caller)
            .await
            .ok_or("you are not playing in this game")?;
        let mut g = target.game.lock().await;
        let removed = g.remove_orders(&user, target.power.as_deref(), &strip_code_block(which))?;
        let power = g.power_of(&user).expect("removed");
        let mut text = String::new();
        if removed.is_empty() {
            text.push_str("Nothing to remove.\n");
        }
        for order in removed {
            let _ = writeln!(text, "🗑️ {order}");
        }
        text.push_str(&orders_text(&g, power));
        Ok(Response::text(text))
    }

    async fn orders(&self, caller: &Caller, place: &Place) -> Reply {
        let target = self.target(caller, place).await?;
        let user = self
            .existing_account(caller)
            .await
            .ok_or("you are not playing in this game")?;
        let g = target.game.lock().await;
        let power = g.power_of(&user).ok_or("you are not playing in this game")?;
        let post = Post::text(format!("**{}**\n{}", g.meta.name, orders_text(&g, power)));
        Ok(if target.private {
            Response {
                here: vec![post],
                ..Response::default()
            }
        } else {
            Response {
                here: vec![Post::text("📬 Sent you your orders in a DM.")],
                dm: vec![post],
                delete: false,
                ..Response::default()
            }
        })
    }

    async fn map(&self, caller: &Caller, place: &Place, arg: &str) -> Reply {
        let target = self.target(caller, place).await?;
        let user = self.existing_account(caller).await;
        let (text, picture) = {
            let g = target.game.lock().await;
            if arg.is_empty() {
                // In private, with the caller's orders.
                let viewer = if target.private { user.as_deref() } else { None };
                let mut text = format!("🗺️ **{}**: {}", g.meta.name, phase_label(g.game.phase));
                if viewer.and_then(|u| g.power_of(u)).is_some() {
                    text.push_str(" (with your orders)");
                }
                if let Some(deadline) = g.meta.deadline {
                    let _ = write!(text, "\nDeadline: {}", when(deadline));
                }
                (text, current_picture(&g, viewer))
            } else {
                let n: usize = arg
                    .parse()
                    .ok()
                    .filter(|n| (1..=g.meta.phases.len()).contains(n))
                    .ok_or_else(|| format!("pick a phase from 1 to {}", g.meta.phases.len()))?;
                let text = format!(
                    "🗺️ **{}**: {} (orders and results)",
                    g.meta.name,
                    g.meta.phases[n - 1].label
                );
                (text, phase_picture(&g, n)?)
            }
        };
        Ok(Response {
            here: vec![Post {
                text,
                files: draw(vec![picture]).await,
            }],
            ..Response::default()
        })
    }

    async fn status(&self, caller: &Caller, place: &Place) -> Reply {
        let target = self.target(caller, place).await?;
        let user = self.existing_account(caller).await;
        let g = target.game.lock().await;
        // Whether a power is ready or has orders is private: the caller sees
        // only their own (the game master too), and only in a DM, except in
        // a sandbox.
        let mine = user.as_deref().and_then(|u| g.power_of(u)).filter(|_| place.dm);
        let open = |p| g.meta.sandbox || mine == Some(p);
        let map = g.game.map();
        let mut text = format!("**{}** (`{}`), game master {}\n", g.meta.name, g.meta.id, g.meta.gm);
        match g.meta.status {
            Status::Forming => text.push_str("Waiting for players.\n"),
            Status::Finished => text.push_str("The game is over.\n"),
            Status::Active => {
                let _ = writeln!(text, "**{}**", phase_label(g.game.phase));
                match g.meta.deadline {
                    Some(d) => {
                        let _ = writeln!(text, "Deadline: {}", when(d));
                    }
                    None if g.meta.paused => {
                        let _ = writeln!(
                            text,
                            "⏸️ Paused because players sent no orders: it goes on when everyone is ready, \
                             or when the game master uses `{}resume`.",
                            self.prefix
                        );
                    }
                    None => text.push_str("No deadline: the phase runs when everyone is ready.\n"),
                }
            }
        }
        let waiting = g.waiting_for();
        for p in map.powers() {
            if map.is_neutral(p) {
                let _ = writeln!(
                    text,
                    "▫️ {} (nobody plays it): {} units that always hold",
                    map.power_name(p),
                    g.game.unit_count(p)
                );
                continue;
            }
            let key = g.key(p);
            let player = g.meta.players.get(key);
            let mark = match (g.meta.status, player) {
                (Status::Forming, Some(_)) => "🙋",
                (Status::Forming, None) => "⬜",
                (_, None) => "➖",
                (Status::Finished, _) => "▪️",
                _ if !waiting.contains(&p) => "💤",
                _ if !open(p) => "♟️",
                _ if g.meta.ready.contains(key) => "✅",
                _ if !g.game.orders_of(p).is_empty() => "📝",
                _ => "⏳",
            };
            let who = player.map_or("nobody".to_string(), |u| u.clone());
            let _ = writeln!(
                text,
                "{mark} {} ({who}): {} centers, {} units",
                map.power_name(p),
                g.game.center_count(p),
                g.game.unit_count(p)
            );
        }
        if g.meta.status == Status::Active {
            if g.meta.sandbox {
                text.push_str("✅ ready · 📝 has orders · ⏳ no orders yet · ");
            } else {
                if mine.is_some() {
                    text.push_str("Yours: ✅ ready · 📝 has orders · ⏳ no orders yet\n");
                }
                text.push_str("♟️ has orders to give · ");
            }
            text.push_str("💤 nothing to order · ➖ nobody plays (holds)\n");
        }
        Ok(Response::text(text))
    }

    /// Each power's supply centers, how close it is to winning, and in
    /// winter its builds or disbands.
    async fn centers(&self, caller: &Caller, place: &Place) -> Reply {
        let target = self.target(caller, place).await?;
        let g = target.game.lock().await;
        Ok(Response::text(format!(
            "📊 **{}**, {}\n{}",
            g.meta.name,
            phase_label(g.game.phase),
            standings_text(&g)
        )))
    }

    async fn ready(&self, caller: &Caller, place: &Place, ready: bool) -> Reply {
        let target = self.target(caller, place).await?;
        let user = self
            .existing_account(caller)
            .await
            .ok_or("you are not playing in this game")?;
        let processed = target.game.lock().await.set_ready(&user, ready)?;
        let text = match (ready, processed) {
            (true, true) => {
                self.state.changed.notify_one();
                "✅ Ready. Everyone is ready: the phase has been processed."
            }
            (true, false) => "✅ Ready: your orders are final unless you `unready`.",
            (false, _) => "↩️ Not ready: you can change your orders again.",
        };
        Ok(Response::text(text))
    }

    async fn process(&self, caller: &Caller, place: &Place) -> Reply {
        let target = self.target(caller, place).await?;
        let user = self
            .existing_account(caller)
            .await
            .ok_or("only the game master can do that")?;
        target.game.lock().await.force_process(&user)?;
        self.state.changed.notify_one();
        let main = self.links.lock().await.games.get(&target.id).map(|p| p.channel.clone());
        Ok(Response::text(match main {
            Some(channel) if channel == place.channel => "⚙️ Processed.".to_string(),
            Some(channel) => format!("⚙️ Processed: the results are in <#{channel}>."),
            None => format!(
                "⚙️ Processed. No channel gets this game's results: link one with `{}game {}`.",
                self.prefix, target.id
            ),
        }))
    }

    /// Sends a DM to each player with empty orders. Who that is stays
    /// private, even from the game master, so the answer doesn't say.
    async fn remind(&self, caller: &Caller, place: &Place) -> Reply {
        let target = self.target(caller, place).await?;
        let user = self.existing_account(caller).await;
        let (name, phase, deadline, players, unfinished) = {
            let g = target.game.lock().await;
            if user.as_deref() != Some(g.meta.gm.as_str()) {
                return Err("only the game master can do that".into());
            }
            if g.meta.status != Status::Active {
                return Err("the game isn't running".into());
            }
            (
                g.meta.name.clone(),
                phase_label(g.game.phase),
                g.meta.deadline,
                ordering(&g),
                unfinished(&g),
            )
        };
        if players.is_empty() {
            return Ok(Response::text("Nobody has anything to order this phase."));
        }
        let deadline = deadline.map_or(String::new(), |d| format!(", deadline {}", when(d)));
        let accounts = self.state.accounts.lock().await;
        let mut response = Response::text(format!(
            "⏰ **{name}**: I'm sending a DM to the players who still have empty orders for {phase}."
        ));
        // Of everyone with orders to give, so this doesn't tell who is missing.
        let unlinked: Vec<String> = players
            .iter()
            .filter(|(_, user)| accounts.discord_of(user).is_none())
            .map(|(power, user)| format!("{user} ({power})"))
            .collect();
        if !unlinked.is_empty() {
            let _ = write!(
                response.here[0].text,
                "\nI can't DM players without a linked Discord account: {}",
                unlinked.join(", ")
            );
        }
        for (user, missing) in &unfinished {
            if let Some(id) = accounts.discord_of(user) {
                let text = reminder_text(
                    &name,
                    &format!("orders needed for {phase}{deadline}"),
                    missing,
                    &self.prefix,
                );
                response.others.push((Dest::User(id.to_string()), Post::text(text)));
            }
        }
        Ok(response)
    }

    async fn deadline(&self, caller: &Caller, place: &Place, arg: &str) -> Reply {
        let target = self.target(caller, place).await?;
        let user = self.existing_account(caller).await.unwrap_or_default();
        let mut g = target.game.lock().await;
        let lower = arg.to_lowercase();
        let (every, value) = match lower.strip_prefix("every") {
            Some(rest) => (true, rest.trim()),
            None => (false, lower.as_str()),
        };
        if !value.is_empty() {
            let seconds = match value {
                "off" | "none" | "never" => None,
                v => Some(parse_duration(v).ok_or("say how long, like `24h`, `2d`, `1d12h` or `90m`")?),
            };
            if every {
                g.set_phase_length(&user, seconds)?;
            } else {
                g.set_deadline(&user, seconds.map(|s| now() + s))?;
            }
        }
        let mut text = match g.meta.deadline {
            Some(d) if g.meta.status == Status::Active => format!(
                "⏰ **{}**: {} is processed {}.",
                g.meta.name,
                phase_label(g.game.phase),
                when(d)
            ),
            _ => format!("**{}** has no deadline now.", g.meta.name),
        };
        if g.meta.settings.has_deadlines() {
            let _ = write!(text, " {}.", g.meta.settings.describe()[0]);
        }
        Ok(Response::text(text))
    }

    // ----- Settings ------------------------------------------------------------------

    async fn settings(&self, caller: &Caller, place: &Place) -> Reply {
        let target = self.target(caller, place).await?;
        let g = target.game.lock().await;
        let mut text = format!("⚙️ **{}** settings:\n{}", g.meta.name, settings_text(&g));
        if g.meta.paused {
            let _ = writeln!(text, "⏸️ The game is paused (`{}resume`).", self.prefix);
        }
        let _ = write!(
            text,
            "The game master changes them with `{0}set` (see `{0}help`); `{0}notify` is how I tell *you* things.",
            self.prefix
        );
        Ok(Response::text(text))
    }

    /// `.set <what> <value>`: the game master changes a setting, before or
    /// during the game.
    async fn set(&self, caller: &Caller, place: &Place, arg: &str) -> Reply {
        let target = self.target(caller, place).await?;
        let user = self
            .existing_account(caller)
            .await
            .ok_or("only the game master can do that")?;
        let (what, value) = arg.split_once(char::is_whitespace).unwrap_or((arg, ""));
        if what.is_empty() {
            return Err(format!(
                "say what to change, like `{0}set schedule mon wed fri 20:00` (`{0}help` lists the settings)",
                self.prefix
            ));
        }
        let mut g = target.game.lock().await;
        if g.meta.gm != user {
            return Err("only the game master can do that".into());
        }
        let mut settings = g.meta.settings.clone();
        if what.eq_ignore_ascii_case("channel") {
            let value = value.trim();
            settings.discord_channel = if value.eq_ignore_ascii_case("off") || value.eq_ignore_ascii_case("none") {
                None
            } else if value.is_empty() || value.eq_ignore_ascii_case("here") {
                if place.dm {
                    return Err("name the channel: `.set channel #maps`".into());
                }
                Some(place.channel.clone())
            } else {
                let (ids, _) = channel_mentions(value);
                Some(
                    ids.into_iter()
                        .next()
                        .ok_or("name the channel like `#maps`, or say `here` or `off`")?,
                )
            };
        } else {
            settings.set(what, value)?;
        }
        g.set_settings(&user, settings)?;
        let mut text = format!("⚙️ **{}** settings now:\n{}", g.meta.name, settings_text(&g));
        if let (Status::Active, Some(d)) = (g.meta.status, g.meta.deadline) {
            let _ = write!(text, "{} ends {}.", phase_label(g.game.phase), when(d));
        }
        drop(g);
        self.state.changed.notify_one();
        Ok(Response::text(text))
    }

    async fn resume(&self, caller: &Caller, place: &Place) -> Reply {
        let target = self.target(caller, place).await?;
        let user = self
            .existing_account(caller)
            .await
            .ok_or("only the game master can do that")?;
        let mut g = target.game.lock().await;
        g.resume(&user)?;
        let text = match g.meta.deadline {
            Some(d) => format!(
                "▶️ **{}** goes on: {} ends {}.",
                g.meta.name,
                phase_label(g.game.phase),
                when(d)
            ),
            None => format!(
                "▶️ **{}** goes on: {} runs when everyone is ready.",
                g.meta.name,
                phase_label(g.game.phase)
            ),
        };
        drop(g);
        self.state.changed.notify_one();
        Ok(Response::text(text))
    }

    /// `.deletegame <id>`: the game master deletes a game. The id must be
    /// typed, so it isn't done by accident.
    async fn delete_game(&self, caller: &Caller, place: &Place, arg: &str) -> Reply {
        let id = arg.trim().trim_matches('`');
        if id.is_empty() {
            let hint = match self.target(caller, place).await {
                Ok(target) => {
                    let name = target.game.lock().await.meta.name.clone();
                    format!(" (to delete **{name}**: `{}deletegame {}`)", self.prefix, target.id)
                }
                Err(_) => String::new(),
            };
            return Err(format!(
                "say which game, by its id: `{}deletegame <id>`{hint}",
                self.prefix
            ));
        }
        self.game_by_id(id).await?;
        let user = self
            .existing_account(caller)
            .await
            .ok_or("only the game master can do that")?;
        let name = self.state.delete_game(id, &user).await.map_err(|e| e.message)?;
        let mut links = self.links.lock().await;
        forget_game(&mut links, id);
        self.save(&links);
        Ok(Response::text(format!("🗑️ Deleted **{name}** (`{id}`).")))
    }

    /// `.notify ...`: how and when the bot tells the caller things.
    async fn notify(&self, caller: &Caller, place: &Place, arg: &str) -> Reply {
        let (user, note) = self.account(caller).await?;
        let mut prefs = self.state.accounts.lock().await.notify_of(&user);
        let words: Vec<String> = arg.split_whitespace().map(str::to_lowercase).collect();
        let words: Vec<&str> = words.iter().map(String::as_str).collect();
        let on_off = |v: Option<&&str>| match v {
            Some(&"on") | Some(&"yes") => Ok(true),
            Some(&"off") | Some(&"no") => Ok(false),
            _ => Err("say `on` or `off`".to_string()),
        };
        let reminders = |rest: &[&str]| -> Result<Option<Vec<u64>>, String> {
            match rest {
                ["default"] => Ok(None),
                [] => Err("say when, like `reminders 12h 1h`, or `off` or `default`".into()),
                rest => parse_reminders(&rest.join(" ")).map(Some),
            }
        };
        let mut game_line = None;
        match words.as_slice() {
            [] => {}
            ["reminders", rest @ ..] => prefs.reminders = reminders(rest)?,
            ["phase", rest @ ..] => prefs.new_phase = on_off(rest.first())?,
            ["alerts", rest @ ..] => prefs.alerts = on_off(rest.first())?,
            ["via", how] => {
                prefs.via = match *how {
                    "channel" => Via::Channel,
                    "dm" | "dms" => Via::Dm,
                    "both" => Via::Both,
                    _ => return Err("say `via channel`, `via dm` or `via both`".into()),
                }
            }
            ["game", rest @ ..] => {
                let target = self.target(caller, place).await?;
                let name = target.game.lock().await.meta.name.clone();
                let game = prefs.games.entry(target.id.clone()).or_default();
                match rest {
                    ["mute"] => game.muted = true,
                    ["unmute"] => game.muted = false,
                    ["reminders", rest @ ..] => game.reminders = reminders(rest)?,
                    _ => {
                        return Err(format!(
                            "say `{0}notify game mute`, `{0}notify game unmute` or `{0}notify game reminders 2h`",
                            self.prefix
                        ));
                    }
                }
                if !game.muted && game.reminders.is_none() {
                    prefs.games.remove(&target.id);
                }
                game_line = Some(name);
            }
            _ => {
                return Err(format!(
                    "I don't know that: try `{0}notify reminders 12h 1h`, `{0}notify phase off`, `{0}notify via dm` \
                     or `{0}notify game mute`",
                    self.prefix
                ));
            }
        }
        if !words.is_empty() {
            self.state.accounts.lock().await.set_notify(&user, prefs.clone())?;
        }
        let mut text = String::from(if words.is_empty() {
            "🔔 How I tell you things:\n"
        } else {
            "🔔 Done. How I tell you things now:\n"
        });
        for line in prefs.describe() {
            let _ = writeln!(text, "• {line}");
        }
        // What applies in the game this place is about, if any.
        if let Ok(target) = self.target(caller, place).await {
            let g = target.game.lock().await;
            let r = prefs.reminders_in(&target.id, &g.meta.settings);
            let what = if prefs.muted(&target.id) {
                "muted".to_string()
            } else if r.is_empty() {
                "no reminders".to_string()
            } else {
                format!("reminders {} before the deadline", reminders_text(&r))
            };
            let _ = writeln!(text, "In **{}**: {what}.", g.meta.name);
        } else if let Some(name) = game_line {
            let _ = writeln!(text, "(for **{name}**)");
        }
        Ok(Response::text(format!("{text}{note}")))
    }

    // ----- Posting on its own -----------------------------------------------------

    /// Links each game's channel as its settings say (they can be changed on
    /// the website), and copies links from before games had settings into
    /// their settings.
    async fn sync_channels(&self) {
        // Games deleted on the website.
        {
            let ids: Vec<String> = self.state.games.lock().await.keys().cloned().collect();
            let mut links = self.links.lock().await;
            let gone: Vec<String> = links
                .games
                .keys()
                .chain(links.channels.values().map(|l| &l.game))
                .chain(links.current.values())
                .filter(|id| !ids.contains(id))
                .cloned()
                .collect();
            if !gone.is_empty() {
                for id in gone {
                    forget_game(&mut links, &id);
                }
                self.save(&links);
            }
        }
        for game in self.all_games().await {
            let mut g = game.lock().await;
            if g.meta.sandbox {
                continue;
            }
            let id = g.meta.id.clone();
            let want = g.meta.settings.discord_channel.clone();
            let mut links = self.links.lock().await;
            let have = links.games.get(&id).map(|p| (p.channel.clone(), p.from_settings));
            match (want, have) {
                (Some(c), Some((h, from_settings))) if c == h => {
                    if !from_settings {
                        links.games.get_mut(&id).expect("there").from_settings = true;
                        self.save(&links);
                    }
                }
                (Some(c), _) => self.set_main_channel(&mut links, &id, &c, &g),
                (None, Some((h, false))) => {
                    if g.set_discord_channel(Some(h)).is_ok() {
                        links.games.get_mut(&id).expect("there").from_settings = true;
                        self.save(&links);
                    }
                }
                (None, Some((_, true))) => {
                    links.games.remove(&id);
                    links.channels.retain(|_, l| l.game != id || l.power.is_some());
                    self.save(&links);
                }
                (None, None) => {}
            }
        }
    }

    /// What to post: results of newly processed phases and the new phase's
    /// map in each game's channel, the end of the game, deadlines moved or
    /// games paused for missing orders, and reminders before deadlines.
    /// Players are mentioned or sent DMs as they chose (`.notify`), but
    /// reminders are always DMs, to players with empty orders.
    pub async fn announcements(&self) -> Vec<(Dest, Post)> {
        self.sync_channels().await;
        let posted: Vec<(String, Posted)> = self.links.lock().await.games.clone().into_iter().collect();
        let mut out = Vec::new();
        for (id, mut p) in posted {
            let Ok(game) = self.state.game(&id).await else { continue };
            let mut posts: Vec<(String, Vec<Picture>)> = Vec::new();
            let mut new_phase = None;
            let notices;
            let (name, phase, deadline, active, settings, ordering_now, unfinished_now, players, gm);
            {
                let g = game.lock().await;
                let started = p.status == Status::Forming && g.meta.status != Status::Forming;
                if started {
                    posts.push((format!("🎲 **{}** has started!", g.meta.name), Vec::new()));
                }
                let processed = p.phases < g.meta.phases.len();
                for n in p.phases + 1..=g.meta.phases.len() {
                    let results: Result<ResultsFile, String> = g
                        .phase_dir(n)
                        .ok_or_else(|| "no such phase".to_string())
                        .and_then(|d| read_json(&d.join("results.json")));
                    match (results, phase_picture(&g, n)) {
                        (Ok(results), Ok(picture)) => posts.push((results_text(&g, &results), vec![picture])),
                        (Err(e), _) | (_, Err(e)) => eprintln!("Discord: game {id}, phase {n}: {e}"),
                    }
                }
                if g.meta.status == Status::Finished && p.status != Status::Finished {
                    let text = match g.game.winner {
                        Some(w) => format!(
                            "🏆 **{}** wins **{}** with {} supply centers!",
                            g.game.power_name(w),
                            g.meta.name,
                            g.game.center_count(w)
                        ),
                        None => format!("🏁 **{}** is over.", g.meta.name),
                    };
                    posts.push((text, vec![current_picture(&g, None)]));
                } else if g.meta.status == Status::Active && (started || processed) {
                    let mut text = format!("🗺️ **{}**: now **{}**", g.meta.name, phase_label(g.game.phase));
                    if let Some(d) = g.meta.deadline {
                        let _ = write!(text, ", deadline {}", when(d));
                    }
                    if g.game.phase.kind == PhaseKind::Adjustment {
                        text.push('\n');
                        text.push_str(&standings_text(&g));
                    }
                    new_phase = Some(text);
                    posts.push((String::new(), vec![current_picture(&g, None)]));
                }
                notices = g
                    .meta
                    .notices
                    .iter()
                    .filter(|n| n.n > p.notices)
                    .cloned()
                    .collect::<Vec<_>>();
                if let Some(last) = g.meta.notices.last() {
                    p.notices = p.notices.max(last.n);
                }
                name = g.meta.name.clone();
                phase = phase_label(g.game.phase);
                deadline = g.meta.deadline;
                active = g.meta.status == Status::Active;
                settings = g.meta.settings.clone();
                ordering_now = ordering(&g);
                unfinished_now = unfinished(&g);
                players = g
                    .meta
                    .players
                    .iter()
                    .filter_map(|(key, user)| {
                        let power = g.power(key)?;
                        Some((key.clone(), (g.game.power_name(power).to_string(), user.clone())))
                    })
                    .collect::<BTreeMap<String, (String, String)>>();
                gm = g.meta.gm.clone();
                p.phases = g.meta.phases.len();
                p.status = g.meta.status;
            }

            let accounts = self.state.accounts.lock().await;
            let mut dms: Vec<(String, String)> = Vec::new();
            let mut alert_posts = Vec::new();

            // The new phase: name who has to order.
            if let Some(header) = new_phase {
                let who = audience(&accounts, &id, &ordering_now, |n| n.new_phase);
                let mut text = header;
                if !who.channel.is_empty() {
                    let _ = write!(text, "\nOrders needed from: {}", who.channel.join(", "));
                }
                for user in who.dm {
                    dms.push((user, format!("{text}\nSend me your orders for **{name}**.")));
                }
                match posts.last_mut() {
                    Some((last, _)) if last.is_empty() => *last = text,
                    _ => posts.push((text, Vec::new())),
                }
            }

            // Deadlines moved or the game paused for missing orders.
            for n in notices {
                let missing: Vec<(String, String)> = n.missing.iter().filter_map(|k| players.get(k).cloned()).collect();
                let who = audience(&accounts, &id, &missing, |p| p.alerts);
                let names = if who.channel.is_empty() {
                    "some players".to_string()
                } else {
                    who.channel.join(", ")
                };
                let label = phase_label(n.phase);
                let text = match n.kind {
                    NoticeKind::Extended { until, count, of } => format!(
                        "⏳ **{name}**: {names} sent no orders for {label}, so the deadline moves to {} ({count} of {of}).",
                        when(until)
                    ),
                    NoticeKind::Paused => {
                        let gm = match accounts.discord_of(&gm) {
                            Some(d) => format!("<@{d}>"),
                            None => gm.clone(),
                        };
                        format!(
                            "⏸️ **{name}** is paused: {names} sent no orders for {label}. It goes on when everyone is \
                             ready, or when the game master ({gm}) uses `{}resume`.",
                            self.prefix
                        )
                    }
                };
                for user in who.dm {
                    dms.push((user, text.clone()));
                }
                alert_posts.push(text);
            }

            // Reminders: a DM to each player with empty orders, at the times
            // they chose (or the game's), except those already past when the
            // deadline was set. Never in the channel: that would tell who
            // hasn't ordered.
            let t = now();
            if p.deadline != deadline {
                p.deadline = deadline;
                p.deadline_set = t;
                p.sent.clear();
            } else if let Some(d) = deadline.filter(|_| active && posts.is_empty()) {
                for (_, user) in &ordering_now {
                    let times = accounts.notify_of(user).reminders_in(&id, &settings);
                    let sent = p.sent.entry(user.clone()).or_default();
                    let due: Vec<u64> = times
                        .into_iter()
                        .filter(|&r| t + r >= d && p.deadline_set + r < d && !sent.contains(&r))
                        .collect();
                    if due.is_empty() {
                        continue;
                    }
                    // Used up even if there is nothing to remind them of, so
                    // removing an order later doesn't bring an old one back.
                    sent.extend(due);
                    if let (Some(missing), Some(discord)) = (unfinished_now.get(user), accounts.discord_of(user)) {
                        let what = format!(
                            "{phase} is processed in {} ({}), and you have empty orders",
                            duration_text(d.saturating_sub(t).div_ceil(60) * 60),
                            when(d)
                        );
                        dms.push((discord.to_string(), reminder_text(&name, &what, missing, &self.prefix)));
                    }
                }
            }
            drop(accounts);

            let channel = p.channel.clone();
            {
                let mut links = self.links.lock().await;
                if let Some(slot) = links.games.get_mut(&id) {
                    *slot = p;
                    self.save(&links);
                }
            }
            for (text, pictures) in posts {
                out.push((
                    Dest::Channel(channel.clone()),
                    Post {
                        text,
                        files: draw(pictures).await,
                    },
                ));
            }
            for text in alert_posts {
                out.push((Dest::Channel(channel.clone()), Post::text(text)));
            }
            for (user, text) in dms {
                out.push((Dest::User(user), Post::text(text)));
            }
        }
        out
    }
}

#[cfg(test)]
mod tests;
