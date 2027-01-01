//! A game's settings, chosen by its game master: when phases end, what
//! happens when a player sent no orders, reminders, and where the Discord bot
//! posts. Also each player's own notification preferences.

use std::collections::BTreeMap;

use dorkplomacy_engine::game::PhaseKind;
use jiff::Timestamp;
use jiff::civil::{Date, Weekday};
use jiff::tz::TimeZone;
use serde::{Deserialize, Serialize};

const HOUR: u64 = 3600;
const DAY: u64 = 24 * HOUR;

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Settings {
    /// When a phase ends (its deadline).
    pub schedule: Schedule,
    /// Seconds retreat and build phases get; `None`: they follow the schedule.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub short_phases: Option<u64>,
    /// With a weekly or every-few-days schedule, a phase gets at least this
    /// many seconds; otherwise it ends at the time after.
    pub min_phase: u64,
    /// The time zone the schedule's times are in (IANA name).
    pub timezone: String,
    /// What happens at the deadline when a player sent no orders.
    pub missed: Missed,
    /// A phase runs as soon as everyone who has orders to give is ready
    /// (otherwise only at its deadline).
    pub early: bool,
    /// Seconds before the deadline that players who aren't ready are
    /// reminded (players can choose their own).
    pub reminders: Vec<u64>,
    /// The game starts by itself when every power has a player.
    pub auto_start: bool,
    /// The Discord channel where the bot posts results and maps.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub discord_channel: Option<String>,
}

impl Default for Settings {
    fn default() -> Settings {
        Settings {
            schedule: Schedule::None,
            short_phases: None,
            min_phase: 12 * HOUR,
            timezone: default_timezone(),
            missed: Missed::Process,
            early: true,
            reminders: vec![24 * HOUR, 6 * HOUR, HOUR],
            auto_start: false,
            discord_channel: None,
        }
    }
}

/// When phases end.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum Schedule {
    /// No deadlines: phases run when everyone is ready (or the GM says so).
    None,
    /// Each phase gets this many seconds from when it begins.
    Hours { seconds: u64 },
    /// On these weekdays (1 = Monday … 7 = Sunday) at `time` ("20:00").
    Weekly { days: Vec<u8>, time: String },
    /// At `time`, this many days after the day the phase began.
    EveryDays { days: u32, time: String },
}

/// What happens at the deadline when a player with something to order sent
/// no orders at all.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum Missed {
    /// The phase runs anyway: their units hold (and builds are lost).
    Process,
    /// The deadline moves by `seconds`, up to `times` times; then the phase runs.
    Extend { seconds: u64, times: u32 },
    /// The game pauses until they send orders (and everyone is ready) or the
    /// game master resumes it.
    Pause,
}

/// The server's time zone: `DORK_TIMEZONE`, the system's, or UTC.
pub fn default_timezone() -> String {
    std::env::var("DORK_TIMEZONE")
        .ok()
        .filter(|tz| TimeZone::get(tz).is_ok())
        .or_else(|| TimeZone::system().iana_name().map(str::to_string))
        .unwrap_or_else(|| "UTC".to_string())
}

const WEEKDAYS: [&str; 7] = ["Mon", "Tue", "Wed", "Thu", "Fri", "Sat", "Sun"];

fn weekday_number(day: Weekday) -> u8 {
    day.to_monday_one_offset() as u8
}

/// "20:00" or "8:30" → (hour, minute).
pub fn parse_time(text: &str) -> Option<(i8, i8)> {
    let (h, m) = text.trim().split_once(':')?;
    let (h, m): (i8, i8) = (h.parse().ok()?, m.parse().ok()?);
    ((0..24).contains(&h) && (0..60).contains(&m)).then_some((h, m))
}

impl Settings {
    fn tz(&self) -> TimeZone {
        TimeZone::get(&self.timezone).unwrap_or(TimeZone::UTC)
    }

    /// Unix seconds of `time` on `date` in the schedule's time zone.
    fn at(&self, date: Date, time: (i8, i8)) -> Option<u64> {
        let zoned = date.at(time.0, time.1, 0, 0).to_zoned(self.tz()).ok()?;
        u64::try_from(zoned.timestamp().as_second()).ok()
    }

    /// When a phase of `kind` that begins at `start` ends (`None`: no deadline).
    pub fn deadline_after(&self, start: u64, kind: PhaseKind) -> Option<u64> {
        if kind != PhaseKind::Movement
            && let Some(short) = self.short_phases
        {
            return Some(start + short);
        }
        let today = Timestamp::from_second(start as i64).ok()?.to_zoned(self.tz()).date();
        let earliest = start + self.min_phase;
        match &self.schedule {
            Schedule::None => None,
            Schedule::Hours { seconds } => Some(start + seconds),
            Schedule::Weekly { days, time } => {
                let time = parse_time(time)?;
                let mut date = today;
                for _ in 0..30 {
                    if days.contains(&weekday_number(date.weekday()))
                        && let Some(t) = self.at(date, time).filter(|&t| t >= earliest)
                    {
                        return Some(t);
                    }
                    date = date.tomorrow().ok()?;
                }
                None
            }
            Schedule::EveryDays { days, time } => {
                let time = parse_time(time)?;
                let mut date = today.checked_add(jiff::Span::new().days(i64::from(*days))).ok()?;
                for _ in 0..30 {
                    if let Some(t) = self.at(date, time).filter(|&t| t >= earliest) {
                        return Some(t);
                    }
                    date = date.tomorrow().ok()?;
                }
                None
            }
        }
    }

    pub fn has_deadlines(&self) -> bool {
        self.schedule != Schedule::None
    }

    /// Checks the settings make sense.
    pub fn validate(&self) -> Result<(), String> {
        if TimeZone::get(&self.timezone).is_err() {
            return Err(format!(
                "there is no time zone \"{}\" (use a name like Europe/Stockholm)",
                self.timezone
            ));
        }
        match &self.schedule {
            Schedule::None => {
                if !self.early {
                    return Err("without deadlines, phases have to run when everyone is ready".into());
                }
            }
            Schedule::Hours { seconds } => check_length("a phase", *seconds, 60, 365 * DAY)?,
            Schedule::Weekly { days, time } => {
                if days.is_empty() || days.iter().any(|d| !(1..=7).contains(d)) {
                    return Err("choose at least one weekday".into());
                }
                parse_time(time).ok_or_else(|| format!("\"{time}\" is not a time like 20:00"))?;
            }
            Schedule::EveryDays { days, time } => {
                if !(1..=30).contains(days) {
                    return Err("phases can be from 1 to 30 days apart".into());
                }
                parse_time(time).ok_or_else(|| format!("\"{time}\" is not a time like 20:00"))?;
            }
        }
        if let Some(short) = self.short_phases {
            check_length("retreats and builds", short, 60, 30 * DAY)?;
        }
        if self.min_phase > 7 * DAY {
            return Err("the shortest phase can be at most 7 days".into());
        }
        if let Missed::Extend { seconds, times } = self.missed {
            check_length("the extra time", seconds, 60, 30 * DAY)?;
            if !(1..=10).contains(&times) {
                return Err("the deadline can be moved 1 to 10 times".into());
            }
        }
        check_reminders(&self.reminders)?;
        Ok(())
    }

    /// The settings in words, one line each (without the Discord channel).
    pub fn describe(&self) -> Vec<String> {
        let tz = &self.timezone;
        let mut lines = vec![match &self.schedule {
            Schedule::None => "No deadlines: a phase runs when everyone is ready (or the game master runs it)".into(),
            Schedule::Hours { seconds } => format!("Each phase gets {}", duration_text(*seconds)),
            Schedule::Weekly { days, time } => {
                let names: Vec<&str> = days
                    .iter()
                    .filter_map(|&d| WEEKDAYS.get(usize::from(d).wrapping_sub(1)).copied())
                    .collect();
                format!("Phases end on {} at {time} ({tz})", join_and(&names))
            }
            Schedule::EveryDays { days: 1, time } => format!("Phases end every day at {time} ({tz})"),
            Schedule::EveryDays { days, time } => format!("Phases end every {days} days at {time} ({tz})"),
        }];
        if matches!(self.schedule, Schedule::Weekly { .. } | Schedule::EveryDays { .. }) && self.min_phase > 0 {
            lines.push(format!(
                "A phase gets at least {} (otherwise it ends at the time after)",
                duration_text(self.min_phase)
            ));
        }
        if let Some(short) = self.short_phases {
            lines.push(format!("Retreats and builds get {}", duration_text(short)));
        }
        if self.has_deadlines() || self.short_phases.is_some() {
            lines.push(if self.early {
                "A phase runs early once everyone is ready".into()
            } else {
                "A phase only runs at its deadline, even when everyone is ready".into()
            });
            lines.push(match self.missed {
                Missed::Process => "Players who sent no orders by the deadline: the phase runs anyway (their units hold)".into(),
                Missed::Extend { seconds, times: 1 } => format!(
                    "Players who sent no orders by the deadline: it moves {} once, then the phase runs",
                    duration_text(seconds)
                ),
                Missed::Extend { seconds, times } => format!(
                    "Players who sent no orders by the deadline: it moves {}, up to {times} times, then the phase runs",
                    duration_text(seconds)
                ),
                Missed::Pause => {
                    "Players who sent no orders by the deadline: the game pauses until they do or the game master resumes it".into()
                }
            });
            lines.push(if self.reminders.is_empty() {
                "No reminders before deadlines".into()
            } else {
                format!(
                    "Reminders {} before the deadline, by DM to players with empty orders",
                    reminders_text(&self.reminders)
                )
            });
        }
        if self.auto_start {
            lines.push("The game starts by itself when every power has a player".into());
        }
        lines
    }

    /// Changes one setting from text, as typed after `.set` in Discord:
    /// `schedule mon wed fri 20:00`, `missed extend 24h x2`, `early off`, …
    /// (The Discord channel is set by the bot itself.)
    pub fn set(&mut self, what: &str, value: &str) -> Result<(), String> {
        let value = value.trim().to_lowercase();
        let off = matches!(value.as_str(), "off" | "none" | "no" | "never");
        let on_off = |v: &str| match v {
            "on" | "yes" | "true" => Ok(true),
            "off" | "no" | "false" => Ok(false),
            _ => Err("say `on` or `off`".to_string()),
        };
        let mut new = self.clone();
        match what.to_lowercase().as_str() {
            "schedule" | "deadlines" => new.schedule = parse_schedule(&value)?,
            "retreats" | "builds" | "short" => {
                new.short_phases = if off { None } else { Some(need_duration(&value)?) };
            }
            "minimum" | "min" => new.min_phase = if off { 0 } else { need_duration(&value)? },
            "timezone" | "tz" => {
                // Time zone names are case-sensitive in places; find the real one.
                let typed = value.as_str();
                new.timezone = jiff::tz::db()
                    .available()
                    .find(|n| n.as_str().eq_ignore_ascii_case(typed))
                    .map(|n| n.as_str().to_string())
                    .unwrap_or_else(|| typed.to_string());
            }
            "missed" => new.missed = parse_missed(&value)?,
            "early" => new.early = on_off(&value)?,
            "reminders" => new.reminders = parse_reminders(&value)?,
            "autostart" | "auto_start" | "auto-start" => new.auto_start = on_off(&value)?,
            other => return Err(format!("there is no setting \"{other}\"")),
        }
        new.validate()?;
        *self = new;
        Ok(())
    }
}

fn check_length(what: &str, seconds: u64, min: u64, max: u64) -> Result<(), String> {
    if seconds < min || seconds > max {
        return Err(format!(
            "{what} can be from {} to {}",
            duration_text(min),
            duration_text(max)
        ));
    }
    Ok(())
}

pub fn check_reminders(reminders: &[u64]) -> Result<(), String> {
    if reminders.len() > 5 {
        return Err("at most 5 reminders".into());
    }
    for &r in reminders {
        check_length("a reminder", r, 5 * 60, 7 * DAY)?;
    }
    Ok(())
}

fn need_duration(text: &str) -> Result<u64, String> {
    parse_duration(text).ok_or_else(|| "say how long, like `24h`, `2d`, `1d12h` or `90m`".to_string())
}

/// `mon wed fri 20:00`, `mon-fri 19:30`, `every 2d 20:00`, `every day 20:00`,
/// `48h` (each phase gets 48 hours), or `off`.
pub fn parse_schedule(text: &str) -> Result<Schedule, String> {
    let text = text.trim().to_lowercase();
    if matches!(text.as_str(), "off" | "none" | "never") {
        return Ok(Schedule::None);
    }
    let words: Vec<&str> = text
        .split(|c: char| c.is_whitespace() || c == ',')
        .filter(|w| !w.is_empty())
        .collect();
    let help = "say when phases end, like `mon wed fri 20:00`, `every 2d 20:00` or `off`";
    let Some((&time, rest)) = words.split_last() else {
        return Err(help.into());
    };
    if parse_time(time).is_none() {
        // No time: "48h", each phase gets that long.
        return match parse_duration(&text) {
            Some(seconds) => Ok(Schedule::Hours { seconds }),
            None => Err(help.into()),
        };
    }
    let time = {
        let (h, m) = parse_time(time).expect("checked");
        format!("{h:02}:{m:02}")
    };
    if rest.first() == Some(&"every") {
        let days = match &rest[1..] {
            ["day"] | ["daily"] => 1,
            [n] => {
                let n = n.trim_end_matches("days").trim_end_matches("day").trim_end_matches('d');
                n.parse::<u32>().map_err(|_| help.to_string())?
            }
            [n, "days" | "day"] => n.parse::<u32>().map_err(|_| help.to_string())?,
            _ => return Err(help.into()),
        };
        return Ok(Schedule::EveryDays { days, time });
    }
    if rest == ["daily"] {
        return Ok(Schedule::EveryDays { days: 1, time });
    }
    let day = |w: &str| -> Option<u8> {
        let w = w.get(..3)?;
        WEEKDAYS
            .iter()
            .position(|d| d.eq_ignore_ascii_case(w))
            .map(|i| i as u8 + 1)
    };
    let mut days = Vec::new();
    for w in rest {
        if let Some((a, b)) = w.split_once('-') {
            let (a, b) = (day(a).ok_or(help)?, day(b).ok_or(help)?);
            let mut d = a;
            loop {
                days.push(d);
                if d == b {
                    break;
                }
                d = d % 7 + 1;
            }
        } else {
            days.push(day(w).ok_or(help)?);
        }
    }
    if days.is_empty() {
        return Err(help.into());
    }
    days.sort_unstable();
    days.dedup();
    Ok(Schedule::Weekly { days, time })
}

/// `process`, `pause`, `extend 24h x2` (or `extend 24h 2`, or `extend 24h`
/// for once).
pub fn parse_missed(text: &str) -> Result<Missed, String> {
    let words: Vec<&str> = text.split_whitespace().collect();
    let help = "say `process`, `pause` or `extend 24h x2`";
    match words.as_slice() {
        ["process" | "run" | "continue"] => Ok(Missed::Process),
        ["pause"] => Ok(Missed::Pause),
        ["extend" | "grace", length, rest @ ..] => {
            let seconds = need_duration(length)?;
            let times = match rest {
                [] => 1,
                [n] => n
                    .trim_start_matches('x')
                    .trim_end_matches('x')
                    .parse()
                    .map_err(|_| help.to_string())?,
                [n, "times" | "time"] => n.parse().map_err(|_| help.to_string())?,
                _ => return Err(help.into()),
            };
            Ok(Missed::Extend { seconds, times })
        }
        _ => Err(help.into()),
    }
}

/// `24h 6h 1h` or `off`, longest first.
pub fn parse_reminders(text: &str) -> Result<Vec<u64>, String> {
    let text = text.trim();
    if matches!(text, "off" | "none" | "never") {
        return Ok(Vec::new());
    }
    let mut out = text
        .split(|c: char| c.is_whitespace() || c == ',')
        .filter(|w| !w.is_empty())
        .map(|w| parse_duration(w).ok_or_else(|| format!("\"{w}\" is not a time like 6h or 30m")))
        .collect::<Result<Vec<u64>, String>>()?;
    out.sort_unstable_by(|a, b| b.cmp(a));
    out.dedup();
    check_reminders(&out)?;
    Ok(out)
}

/// "1d12h", "90m", "2w", or a number of hours.
pub fn parse_duration(text: &str) -> Option<u64> {
    let text = text.trim().to_lowercase();
    if let Ok(hours) = text.parse::<f64>() {
        return (hours > 0.0 && hours <= 24.0 * 365.0).then(|| (hours * 3600.0).round() as u64);
    }
    let mut total = 0u64;
    let mut number = String::new();
    for c in text.chars().filter(|c| !c.is_whitespace()) {
        if c.is_ascii_digit() {
            number.push(c);
            continue;
        }
        let unit = match c {
            'w' => 7 * DAY,
            'd' => DAY,
            'h' => HOUR,
            'm' => 60,
            _ => return None,
        };
        total += number.parse::<u64>().ok()? * unit;
        number.clear();
    }
    (number.is_empty() && total > 0 && total <= 365 * DAY).then_some(total)
}

/// "2 days 3 hours".
pub fn duration_text(seconds: u64) -> String {
    let (d, h, m) = (seconds / DAY, seconds % DAY / HOUR, seconds % HOUR / 60);
    let part = |n: u64, unit: &str| match n {
        0 => None,
        1 => Some(format!("1 {unit}")),
        n => Some(format!("{n} {unit}s")),
    };
    let parts: Vec<String> = [part(d, "day"), part(h, "hour"), part(m, "minute")]
        .into_iter()
        .flatten()
        .collect();
    if parts.is_empty() {
        "no time".into()
    } else {
        parts.join(" ")
    }
}

/// "24 hours, 6 hours and 1 hour".
pub fn reminders_text(reminders: &[u64]) -> String {
    let texts: Vec<String> = reminders.iter().map(|&r| duration_text(r)).collect();
    join_and(&texts.iter().map(String::as_str).collect::<Vec<_>>())
}

fn join_and(items: &[&str]) -> String {
    match items {
        [] => String::new(),
        [one] => one.to_string(),
        [rest @ .., last] => format!("{} and {last}", rest.join(", ")),
    }
}

// ----- Players' notification preferences -----------------------------------------

/// How a player wants to be told things, kept with their account.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct NotifyPrefs {
    /// Seconds before deadlines to be reminded; `None`: as each game's
    /// settings say; empty: never.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub reminders: Option<Vec<u64>>,
    /// Be mentioned when a phase begins that they have orders for.
    pub new_phase: bool,
    /// Be mentioned when a deadline is moved or the game pauses because of
    /// missing orders.
    pub alerts: bool,
    pub via: Via,
    /// Game id to what is different in that game.
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    pub games: BTreeMap<String, GamePrefs>,
}

impl Default for NotifyPrefs {
    fn default() -> NotifyPrefs {
        NotifyPrefs {
            reminders: None,
            new_phase: true,
            alerts: true,
            via: Via::Channel,
            games: BTreeMap::new(),
        }
    }
}

/// Where the bot tells a player things. Reminders are always direct messages.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Via {
    /// Mentioned in the game's channel.
    #[default]
    Channel,
    /// In a direct message.
    Dm,
    Both,
}

impl Via {
    pub fn channel(self) -> bool {
        self != Via::Dm
    }

    pub fn dm(self) -> bool {
        self != Via::Channel
    }
}

/// A player's preferences for one game.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct GamePrefs {
    /// Nothing at all for this game (the channel posts still happen).
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub muted: bool,
    /// Reminder times for this game, instead of the player's usual ones.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub reminders: Option<Vec<u64>>,
}

impl NotifyPrefs {
    pub fn muted(&self, game: &str) -> bool {
        self.games.get(game).is_some_and(|g| g.muted)
    }

    /// The reminder times that apply in a game: the player's for that game,
    /// else their own, else the game's.
    pub fn reminders_in(&self, game: &str, settings: &Settings) -> Vec<u64> {
        if self.muted(game) {
            return Vec::new();
        }
        self.games
            .get(game)
            .and_then(|g| g.reminders.clone())
            .or_else(|| self.reminders.clone())
            .unwrap_or_else(|| settings.reminders.clone())
    }

    pub fn validate(&self) -> Result<(), String> {
        for r in self
            .reminders
            .iter()
            .chain(self.games.values().filter_map(|g| g.reminders.as_ref()))
        {
            check_reminders(r)?;
        }
        Ok(())
    }

    /// The preferences in words.
    pub fn describe(&self) -> Vec<String> {
        let mut lines = vec![
            match &self.reminders {
                None => "Reminders: as each game's settings say".to_string(),
                Some(r) if r.is_empty() => "Reminders: none".to_string(),
                Some(r) => format!("Reminders: {} before deadlines", reminders_text(r)),
            },
            format!(
                "When a phase begins: {}",
                if self.new_phase {
                    "mention me"
                } else {
                    "don't mention me"
                }
            ),
            format!(
                "When a deadline moves or a game pauses: {}",
                if self.alerts { "mention me" } else { "don't mention me" }
            ),
            format!(
                "Where: {} (reminders are always direct messages, if you have empty orders)",
                match self.via {
                    Via::Channel => "in the game's channel",
                    Via::Dm => "in a direct message",
                    Via::Both => "in the game's channel and in a direct message",
                }
            ),
        ];
        for (id, g) in &self.games {
            if g.muted {
                lines.push(format!("Game `{id}`: muted"));
            } else if let Some(r) = &g.reminders {
                lines.push(format!(
                    "Game `{id}`: reminders {}",
                    if r.is_empty() {
                        "off".to_string()
                    } else {
                        reminders_text(r)
                    }
                ));
            }
        }
        lines
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn stockholm(schedule: &str) -> Settings {
        Settings {
            schedule: parse_schedule(schedule).unwrap(),
            timezone: "Europe/Stockholm".into(),
            ..Settings::default()
        }
    }

    /// Unix seconds of a time in Stockholm.
    fn t(text: &str) -> u64 {
        let dt: jiff::civil::DateTime = text.parse().unwrap();
        dt.to_zoned(TimeZone::get("Europe/Stockholm").unwrap())
            .unwrap()
            .timestamp()
            .as_second() as u64
    }

    #[test]
    fn weekly_deadlines_fall_on_the_chosen_days() {
        let s = stockholm("mon wed fri 20:00");
        // Monday 2026-12-07 07:00: this evening.
        assert_eq!(
            s.deadline_after(t("2026-12-07T07:00"), PhaseKind::Movement),
            Some(t("2026-12-07T20:00"))
        );
        // Monday 10:00 is less than 12 hours before: Wednesday.
        assert_eq!(
            s.deadline_after(t("2026-12-07T10:00"), PhaseKind::Movement),
            Some(t("2026-12-09T20:00"))
        );
        assert_eq!(
            s.deadline_after(t("2026-12-07T19:00"), PhaseKind::Movement),
            Some(t("2026-12-09T20:00"))
        );
        // Friday night: next Monday.
        assert_eq!(
            s.deadline_after(t("2026-12-11T21:00"), PhaseKind::Movement),
            Some(t("2026-12-14T20:00"))
        );
        // Across the change to summer time (29 March 2026), still 20:00 local.
        let s = stockholm("sun 20:00");
        assert_eq!(
            s.deadline_after(t("2026-03-27T12:00"), PhaseKind::Movement),
            Some(t("2026-03-29T20:00"))
        );
        assert_eq!(t("2026-03-29T20:00") - t("2026-03-28T20:00"), 23 * 3600);
    }

    #[test]
    fn every_few_days_and_short_phases() {
        let mut s = stockholm("every 2d 20:00");
        assert_eq!(
            s.deadline_after(t("2026-12-07T23:30"), PhaseKind::Movement),
            Some(t("2026-12-09T20:00"))
        );
        s.schedule = parse_schedule("every day 08:00").unwrap();
        assert_eq!(
            s.deadline_after(t("2026-12-06T07:00"), PhaseKind::Movement),
            Some(t("2026-12-07T08:00"))
        );
        // From 23:00, 08:00 the next morning is only 9 hours away: a day later.
        assert_eq!(
            s.deadline_after(t("2026-12-06T23:00"), PhaseKind::Movement),
            Some(t("2026-12-08T08:00"))
        );
        s.min_phase = 0;
        assert_eq!(
            s.deadline_after(t("2026-12-06T23:00"), PhaseKind::Movement),
            Some(t("2026-12-07T08:00"))
        );
        // Retreats and builds follow the schedule unless they have their own length.
        assert_eq!(
            s.deadline_after(t("2026-12-06T07:00"), PhaseKind::Retreat),
            Some(t("2026-12-07T08:00"))
        );
        s.short_phases = Some(12 * HOUR);
        assert_eq!(
            s.deadline_after(t("2026-12-06T07:00"), PhaseKind::Adjustment),
            Some(t("2026-12-06T19:00"))
        );
        assert_eq!(Settings::default().deadline_after(5, PhaseKind::Movement), None);
    }

    #[test]
    fn settings_are_set_from_text() {
        let mut s = Settings::default();
        s.set("schedule", "Mon-Wed, fri 8:30").unwrap();
        assert_eq!(
            s.schedule,
            Schedule::Weekly {
                days: vec![1, 2, 3, 5],
                time: "08:30".into()
            }
        );
        s.set("schedule", "sat-mon 20:00").unwrap();
        assert_eq!(
            s.schedule,
            Schedule::Weekly {
                days: vec![1, 6, 7],
                time: "20:00".into()
            }
        );
        s.set("schedule", "every 3 days 21:15").unwrap();
        assert_eq!(
            s.schedule,
            Schedule::EveryDays {
                days: 3,
                time: "21:15".into()
            }
        );
        s.set("schedule", "48h").unwrap();
        assert_eq!(s.schedule, Schedule::Hours { seconds: 48 * HOUR });
        s.set("missed", "extend 24h x2").unwrap();
        assert_eq!(s.missed, Missed::Extend { seconds: DAY, times: 2 });
        s.set("missed", "pause").unwrap();
        s.set("reminders", "1h 24h").unwrap();
        assert_eq!(s.reminders, [DAY, HOUR]);
        s.set("timezone", "america/new_york").unwrap();
        assert_eq!(s.timezone, "America/New_York");
        s.set("early", "off").unwrap();
        s.set("retreats", "12h").unwrap();
        assert_eq!(s.short_phases, Some(12 * HOUR));

        let before = s.clone();
        assert!(s.set("schedule", "someday").is_err());
        assert!(s.set("timezone", "Mars/Olympus").is_err());
        assert!(s.set("missed", "extend 24h x20").is_err());
        assert!(s.set("reminders", "1h 2h 3h 4h 5h 6h").is_err());
        assert!(
            s.set("schedule", "off").is_err(),
            "phases must be able to run: early is off"
        );
        assert!(s.set("colour", "blue").is_err());
        assert_eq!(s, before, "a bad value changes nothing");

        let lines = s.describe().join("\n");
        assert!(lines.contains("Each phase gets 2 days"), "{lines}");
        assert!(lines.contains("Retreats and builds get 12 hours"), "{lines}");
        assert!(lines.contains("the game pauses"), "{lines}");
        assert!(lines.contains("Reminders 1 day and 1 hour before"), "{lines}");
    }

    #[test]
    fn players_choose_their_reminders() {
        let game = Settings::default();
        let mut me = NotifyPrefs::default();
        assert_eq!(me.reminders_in("g1", &game), game.reminders);
        me.reminders = Some(vec![2 * HOUR]);
        assert_eq!(me.reminders_in("g1", &game), [2 * HOUR]);
        me.games.insert(
            "g2".into(),
            GamePrefs {
                muted: false,
                reminders: Some(vec![]),
            },
        );
        assert!(me.reminders_in("g2", &game).is_empty());
        me.games.entry("g1".into()).or_default().muted = true;
        assert!(me.reminders_in("g1", &game).is_empty());
        assert!(me.describe().join("\n").contains("Game `g1`: muted"));
    }

    #[test]
    fn old_settings_files_still_load() {
        let s: Settings = serde_json::from_str(r#"{"schedule":{"kind":"hours","seconds":7200}}"#).unwrap();
        assert_eq!(s.schedule, Schedule::Hours { seconds: 7200 });
        assert!(s.early);
        let p: NotifyPrefs = serde_json::from_str("{}").unwrap();
        assert_eq!(p, NotifyPrefs::default());
    }

    #[test]
    fn durations() {
        assert_eq!(parse_duration("24h"), Some(24 * 3600));
        assert_eq!(parse_duration("1d12h"), Some(36 * 3600));
        assert_eq!(parse_duration("1d 30m"), Some(24 * 3600 + 1800));
        assert_eq!(parse_duration("1.5"), Some(5400));
        assert_eq!(parse_duration("2w"), Some(14 * 24 * 3600));
        assert_eq!(parse_duration("12"), Some(12 * 3600));
        assert_eq!(parse_duration("h"), None);
        assert_eq!(parse_duration("5x"), None);
        assert_eq!(parse_duration("0"), None);
        assert_eq!(parse_duration("400d"), None);
        assert_eq!(duration_text(36 * 3600), "1 day 12 hours");
        assert_eq!(duration_text(3600 + 60), "1 hour 1 minute");
    }
}
