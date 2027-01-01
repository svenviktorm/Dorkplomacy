//! The Discord bot, in the spirit of ImpDip's: players send it their orders,
//! it posts the map and the results of each phase in the game's channel and
//! sends a DM to players with empty orders before the deadline.
//!
//! A game has a *main channel* (its settings' `discord_channel`: set with
//! `.newgame`, `.set channel`, `.game <id>` or on the website) where
//! results and maps are posted. Players choose how they are told things
//! (`.notify`): mentioned there, in a DM, or not at all; reminders are always
//! DMs. Orders are given
//! in a DM to the bot, or in a power's private *orders channel*
//! (`.orderchannel <power>`), never in the main channel.
//!
//! Discord users don't need a website account: the first time they join a
//! game the bot makes one named after them (without a password; `.web`
//! sends a login link). Someone who already has an account links it with a
//! code from the website (`.link CODE`).
//!
//! What the bot remembers is in `discord.json` in the data folder.

mod commands;
mod png;

use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

use serde::{Deserialize, Serialize};
use serenity::all::{
    ChannelId, ChannelType, Client, Context, CreateAllowedMentions, CreateAttachment, CreateMessage, EventHandler,
    GatewayIntents, Http, Message, Ready, UserId, async_trait,
};
use tokio::sync::Mutex;

use crate::game::Status;
use crate::storage::{read_json_or_default, write_json};
use crate::web::AppState;

/// Settings from the environment (see `main.rs`).
pub struct Config {
    pub token: String,
    /// What commands start with, e.g. "." for `.order`.
    pub prefix: String,
    /// The website's address as players reach it, for links.
    pub public_url: Option<String>,
}

/// Permissions the bot asks for when invited: view channels, send messages,
/// manage messages (to delete orders posted in public), embed links, attach
/// files, read message history.
const PERMISSIONS: u64 = 1024 + 2048 + 8192 + 16384 + 32768 + 65536;

/// Discord's limit on a message's length, with some room to spare.
const MESSAGE_LIMIT: usize = 1900;

/// What the bot remembers (`discord.json`).
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
struct Links {
    /// Channel id to the game it belongs to.
    #[serde(default)]
    channels: BTreeMap<String, ChannelLink>,
    /// Game id to its main channel and what has been posted there.
    #[serde(default)]
    games: BTreeMap<String, Posted>,
    /// Discord user id to the game their DMs are about (`.use`).
    #[serde(default)]
    current: BTreeMap<String, String>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
struct ChannelLink {
    game: String,
    /// The power whose private orders channel this is; `None` for the
    /// game's main channel.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    power: Option<String>,
}

/// A game's main channel, and how far the bot has got posting about it.
#[derive(Clone, Debug, Serialize, Deserialize)]
struct Posted {
    channel: String,
    /// Processed phases already posted.
    phases: usize,
    status: Status,
    /// The deadline `sent` is about.
    #[serde(default)]
    deadline: Option<u64>,
    /// When the bot saw `deadline` set: reminders already past then are
    /// not sent.
    #[serde(default)]
    deadline_set: u64,
    /// User to the reminders already sent them for `deadline` (seconds
    /// before it).
    #[serde(default)]
    sent: BTreeMap<String, Vec<u64>>,
    /// The game's last notice posted.
    #[serde(default)]
    notices: u64,
    /// Made from (or written into) the game's settings. Links from before
    /// games had settings are copied into them once.
    #[serde(default)]
    from_settings: bool,
}

/// Where a post goes: a channel, or a DM to a Discord user.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Dest {
    Channel(String),
    User(String),
}

/// A message to send.
#[derive(Debug, Default)]
pub struct Post {
    pub text: String,
    pub files: Vec<File>,
}

impl Post {
    fn text(text: impl Into<String>) -> Post {
        Post {
            text: text.into(),
            files: Vec::new(),
        }
    }
}

#[derive(Debug)]
pub struct File {
    pub name: String,
    pub data: Vec<u8>,
}

pub struct Bot {
    state: Arc<AppState>,
    prefix: String,
    public_url: Option<String>,
    file: PathBuf,
    links: Mutex<Links>,
}

impl Bot {
    pub fn new(state: Arc<AppState>, config: &Config) -> Result<Bot, String> {
        let file = state.data.join("discord.json");
        Ok(Bot {
            links: Mutex::new(read_json_or_default(&file)?),
            state,
            prefix: config.prefix.clone(),
            public_url: config.public_url.as_ref().map(|u| u.trim_end_matches('/').to_string()),
            file,
        })
    }

    fn save(&self, links: &Links) {
        if let Err(e) = write_json(&self.file, links) {
            eprintln!("Discord: can't save {}: {e}", self.file.display());
        }
    }
}

/// Runs the bot until the server stops.
pub async fn run(state: Arc<AppState>, config: Config) {
    let bot = match Bot::new(state, &config) {
        Ok(bot) => Arc::new(bot),
        Err(e) => {
            eprintln!("Discord: {e}");
            return;
        }
    };
    let intents = GatewayIntents::GUILDS
        | GatewayIntents::GUILD_MESSAGES
        | GatewayIntents::DIRECT_MESSAGES
        | GatewayIntents::MESSAGE_CONTENT;
    let mut client = match Client::builder(&config.token, intents)
        .event_handler(Handler { bot: Arc::clone(&bot) })
        .await
    {
        Ok(client) => client,
        Err(e) => {
            eprintln!("Discord: can't start the bot: {e}");
            return;
        }
    };
    let _ = bot.state.discord.set(Arc::clone(&client.http));
    tokio::spawn(announcer(bot, Arc::clone(&client.http)));
    if let Err(e) = client.start().await {
        eprintln!("Discord: the bot stopped: {e}");
    }
}

struct Handler {
    bot: Arc<Bot>,
}

#[async_trait]
impl EventHandler for Handler {
    async fn ready(&self, _: Context, ready: Ready) {
        println!(
            "Discord: logged in as {}. Invite the bot to a server with \
             https://discord.com/oauth2/authorize?client_id={}&scope=bot&permissions={PERMISSIONS}",
            ready.user.name, ready.application.id
        );
    }

    async fn message(&self, ctx: Context, msg: Message) {
        if msg.author.bot {
            return;
        }
        let Some(input) = msg.content.strip_prefix(&self.bot.prefix) else {
            return;
        };
        let caller = commands::Caller {
            id: msg.author.id.to_string(),
            name: msg.author.name.clone(),
        };
        let place = commands::Place {
            channel: msg.channel_id.to_string(),
            dm: msg.guild_id.is_none(),
        };
        let typing = msg.channel_id.start_typing(&ctx.http);
        let response = self.bot.command(&caller, &place, input).await;
        drop(typing);
        let Some(response) = response else { return };

        if response.delete && msg.delete(&ctx).await.is_err() {
            let _ = send(
                &ctx.http,
                msg.channel_id,
                Post::text("(I can't delete messages here: please delete yours yourself.)"),
            )
            .await;
        }
        for post in response.here {
            if let Err(e) = send(&ctx.http, msg.channel_id, post).await {
                eprintln!("Discord: can't reply in {}: {e}", msg.channel_id);
            }
        }
        for (dest, post) in response.others {
            deliver(&ctx.http, dest, post).await;
        }
        if response.dm.is_empty() {
            return;
        }
        let dm = match msg.author.create_dm_channel(&ctx).await {
            Ok(dm) => dm.id,
            Err(e) => {
                eprintln!("Discord: can't DM {}: {e}", msg.author.name);
                return;
            }
        };
        for post in response.dm {
            if send(&ctx.http, dm, post).await.is_err() {
                let note = "I couldn't send you a DM: allow direct messages from this server's members and try again.";
                let _ = send(&ctx.http, msg.channel_id, Post::text(note)).await;
                break;
            }
        }
    }
}

/// A Discord channel a game can be posted in.
#[derive(Clone, Debug, Serialize)]
pub struct ChannelChoice {
    pub id: String,
    pub name: String,
    /// The server's name.
    pub guild: String,
}

/// The text channels of the Discord servers that both the bot and the
/// Discord user `user` are in (for picking a game's channel on the website).
pub async fn channels_for(http: &Http, user: &str) -> Vec<ChannelChoice> {
    let Some(user) = user.parse::<u64>().ok().filter(|&u| u > 0).map(UserId::new) else {
        return Vec::new();
    };
    let guilds = match http.get_guilds(None, None).await {
        Ok(guilds) => guilds,
        Err(e) => {
            eprintln!("Discord: can't list servers: {e}");
            return Vec::new();
        }
    };
    let mut out = Vec::new();
    for guild in guilds {
        if guild.id.member(http, user).await.is_err() {
            continue;
        }
        let Ok(channels) = guild.id.channels(http).await else {
            continue;
        };
        let mut text: Vec<_> = channels.into_values().filter(|c| c.kind == ChannelType::Text).collect();
        text.sort_by_key(|c| c.position);
        out.extend(text.into_iter().map(|c| ChannelChoice {
            id: c.id.to_string(),
            name: c.name,
            guild: guild.name.clone(),
        }));
    }
    out
}

/// Sends a post, split into several messages if it is long; the files go
/// with the last one. Only users can be mentioned (not @everyone or roles).
async fn send(http: &Http, channel: ChannelId, post: Post) -> Result<(), Box<serenity::Error>> {
    let chunks = split_message(&post.text);
    let last = chunks.len() - 1;
    let mut files = Some(post.files);
    for (i, chunk) in chunks.into_iter().enumerate() {
        let mut message = CreateMessage::new()
            .content(chunk)
            .allowed_mentions(CreateAllowedMentions::new().all_users(true));
        if i == last {
            for file in files.take().unwrap_or_default() {
                message = message.add_file(CreateAttachment::bytes(file.data, file.name));
            }
        }
        channel.send_message(http, message).await?;
    }
    Ok(())
}

/// Splits text into pieces Discord accepts, at line breaks where possible.
/// Always gives at least one piece.
fn split_message(text: &str) -> Vec<String> {
    let mut chunks = vec![String::new()];
    for line in text.split_inclusive('\n') {
        let mut line = line;
        while !line.is_empty() {
            let current = chunks.last_mut().expect("never empty");
            if current.len() + line.len() <= MESSAGE_LIMIT {
                current.push_str(line);
                break;
            }
            if current.is_empty() {
                // A single line that is too long: cut it.
                let mut cut = MESSAGE_LIMIT;
                while !line.is_char_boundary(cut) {
                    cut -= 1;
                }
                current.push_str(&line[..cut]);
                line = &line[cut..];
            }
            chunks.push(String::new());
        }
    }
    if chunks.len() > 1 && chunks.last().is_some_and(String::is_empty) {
        chunks.pop();
    }
    chunks
}

/// Posts new results, maps and reminders whenever a game changes, and checks
/// for due reminders every half minute.
async fn announcer(bot: Arc<Bot>, http: Arc<Http>) {
    loop {
        tokio::select! {
            _ = bot.state.changed.notified() => {}
            _ = tokio::time::sleep(Duration::from_secs(30)) => {}
        }
        for (dest, post) in bot.announcements().await {
            deliver(&http, dest, post).await;
        }
    }
}

/// Sends a post to a channel or a user's DMs; failures are only logged.
async fn deliver(http: &Http, dest: Dest, post: Post) {
    let channel = match &dest {
        Dest::Channel(id) => id.parse::<u64>().ok().filter(|&n| n > 0).map(ChannelId::new),
        Dest::User(id) => match id.parse::<u64>().ok().filter(|&n| n > 0) {
            Some(user) => match UserId::new(user).create_dm_channel(http).await {
                Ok(dm) => Some(dm.id),
                Err(e) => {
                    eprintln!("Discord: can't DM {id}: {e}");
                    None
                }
            },
            None => None,
        },
    };
    let Some(channel) = channel else { return };
    if let Err(e) = send(http, channel, post).await {
        eprintln!("Discord: can't post to {dest:?}: {e}");
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn long_messages_are_split_at_line_breaks() {
        assert_eq!(split_message(""), [""]);
        assert_eq!(split_message("a\nb"), ["a\nb"]);
        let line = format!("{}\n", "x".repeat(1000));
        let chunks = split_message(&line.repeat(3));
        assert_eq!(chunks.len(), 3);
        assert!(chunks.iter().all(|c| c == &line));
        let long = "é".repeat(MESSAGE_LIMIT);
        let chunks = split_message(&long);
        assert_eq!(chunks.len(), 2);
        assert!(chunks.iter().all(|c| c.len() <= MESSAGE_LIMIT));
        assert_eq!(chunks.concat(), long);
    }
}
