//! A whole game played through the bot's commands, without Discord.

use std::path::{Path, PathBuf};

use super::*;
use crate::discord::Config;
use crate::storage::{copy_dir, random_id};
use crate::web::AppState;

struct Setup {
    root: PathBuf,
    bot: Bot,
}

impl Drop for Setup {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.root);
    }
}

fn setup() -> Setup {
    let root = std::env::temp_dir().join(format!("dork-discord-{}", random_id(8)));
    copy_dir(
        &Path::new(env!("CARGO_MANIFEST_DIR")).join("variants/standard"),
        &root.join("variants/standard"),
    )
    .unwrap();
    let state = Arc::new(AppState::load(root.clone(), Some(".".into())).unwrap());
    let config = Config {
        token: String::new(),
        prefix: ".".into(),
        public_url: Some("https://dork.example/".into()),
    };
    let bot = Bot::new(state, &config).unwrap();
    Setup { root, bot }
}

fn viktor() -> Caller {
    Caller {
        id: "1".into(),
        name: "viktor".into(),
    }
}

fn anna() -> Caller {
    Caller {
        id: "2".into(),
        name: "anna_d".into(),
    }
}

const CHANNEL: &str = "100";

fn channel(id: &str) -> Place {
    Place {
        channel: id.into(),
        dm: false,
    }
}

fn dm(of: &Caller) -> Place {
    Place {
        channel: format!("dm{}", of.id),
        dm: true,
    }
}

impl Setup {
    async fn run(&self, who: &Caller, place: &Place, input: &str) -> Response {
        self.bot.command(who, place, input).await.expect("a command")
    }

    /// The text of everything posted where the command was given.
    async fn say(&self, who: &Caller, place: &Place, input: &str) -> String {
        let r = self.run(who, place, input).await;
        r.here.iter().map(|p| p.text.as_str()).collect::<Vec<_>>().join("\n")
    }

    async fn game(&self) -> Arc<Mutex<GameEntry>> {
        self.bot.state.games.lock().await.values().next().unwrap().clone()
    }
}

#[tokio::test]
async fn a_game_is_played_through_the_bot() {
    let s = setup();
    let here = channel(CHANNEL);

    assert!(s.bot.command(&viktor(), &here, "..").await.is_none(), "not for the bot");
    assert!(
        s.bot.command(&viktor(), &here, "dance").await.is_none(),
        "unknown commands are ignored in channels"
    );
    assert!(s.say(&viktor(), &dm(&viktor()), "dance").await.contains(".help"));
    assert!(s.say(&viktor(), &here, "help").await.contains(".order"));

    let text = s.say(&viktor(), &here, "newgame Test Game").await;
    assert!(text.contains("New game **Test Game**"), "{text}");
    assert!(text.contains("I made you the Dorkplomacy account **viktor**"), "{text}");
    assert!(text.contains("https://dork.example/game.html?id="), "{text}");
    let id = s.game().await.lock().await.meta.id.clone();

    assert!(
        s.say(&viktor(), &here, "join france")
            .await
            .contains("viktor plays **France**")
    );
    let text = s.say(&anna(), &here, "join Germany").await;
    assert!(text.contains("anna_d plays **Germany**"), "{text}");
    assert!(
        s.say(&anna(), &here, "join england")
            .await
            .contains("you already play Germany")
    );
    assert!(s.say(&anna(), &here, "start").await.contains("only the game master"));
    assert!(s.say(&viktor(), &here, "start").await.contains("Started"));

    // Starting is posted with the map and pings for everyone with orders to give.
    let posts = s.bot.announcements().await;
    assert_eq!(posts.len(), 2, "{posts:#?}");
    assert!(posts.iter().all(|(c, _)| *c == Dest::Channel(CHANNEL.into())));
    assert!(posts[0].1.text.contains("has started"));
    assert!(
        posts[1].1.text.contains("now **Spring 1901 Movement**"),
        "{}",
        posts[1].1.text
    );
    assert!(
        posts[1].1.text.contains("<@1> (France), <@2> (Germany)"),
        "{}",
        posts[1].1.text
    );
    assert_eq!(posts[1].1.files.len(), 1);
    assert!(s.bot.announcements().await.is_empty(), "posted once");

    // Orders in the main channel are deleted; in a DM they are taken.
    let r = s.run(&viktor(), &here, "order A Par - Bur").await;
    assert!(r.delete);
    assert!(
        s.game()
            .await
            .lock()
            .await
            .game
            .orders_of(dorkplomacy_engine::map::standard::FRANCE)
            .is_empty()
    );

    let text = s
        .say(
            &viktor(),
            &dm(&viktor()),
            "order\n```\nA Par - Bur\nA Mar - Bur\nF Bre - Lon\n```",
        )
        .await;
    assert!(text.contains("✅ A Par - Bur"), "{text}");
    assert!(text.contains("✅ A Mar - Bur"), "{text}");
    assert!(text.contains("❌ `F Bre - Lon`"), "{text}");
    assert!(text.contains("Still without orders: F Bre"), "{text}");
    let text = s.say(&viktor(), &dm(&viktor()), "order A Mar S A Par - Bur").await;
    assert!(
        text.contains("A Mar S A Par - Bur\nA Par - Bur"),
        "a new order replaces the old: {text}"
    );
    let text = s.say(&viktor(), &dm(&viktor()), "remove Paris").await;
    assert!(text.contains("🗑️ A Par - Bur"), "{text}");
    s.say(&viktor(), &dm(&viktor()), "order A Par - Bur; F Bre - Mao").await;

    // .orders in public goes to a DM.
    let r = s.run(&viktor(), &here, "orders").await;
    assert!(r.here[0].text.contains("Sent you"));
    assert!(r.dm[0].text.contains("F Bre - Mao"), "{}", r.dm[0].text);

    // Who is ready or has orders is private, even from the game master: you
    // see your own, and only in a DM.
    let text = s.say(&viktor(), &dm(&viktor()), "status").await;
    assert!(text.contains("📝 France (viktor)"), "{text}");
    assert!(text.contains("♟️ Germany (anna_d)"), "{text}");
    assert!(text.contains("➖ England (nobody)"), "{text}");
    let text = s.say(&viktor(), &here, "status").await;
    assert!(text.contains("♟️ France (viktor)"), "{text}");
    assert!(!text.contains("Yours:"), "{text}");
    s.say(&viktor(), &dm(&viktor()), "ready").await;
    let text = s.say(&anna(), &dm(&anna()), "status").await;
    assert!(text.contains("♟️ France (viktor)"), "{text}");
    assert!(text.contains("⏳ Germany (anna_d)"), "{text}");
    s.say(&viktor(), &dm(&viktor()), "unready").await;

    // The public map shows no orders; one in a DM shows the caller's.
    let r = s.run(&viktor(), &here, "map").await;
    assert_eq!(r.here[0].files.len(), 1);
    assert!(!r.here[0].text.contains("your orders"));
    assert!(
        s.run(&viktor(), &dm(&viktor()), "map").await.here[0]
            .text
            .contains("with your orders")
    );

    // A private orders channel for Germany.
    assert!(
        s.say(&anna(), &channel("200"), "orderchannel germany")
            .await
            .contains("only the game master")
    );
    assert!(
        s.say(&viktor(), &here, "orderchannel germany")
            .await
            .contains("main channel")
    );
    assert!(
        s.say(&viktor(), &channel("200"), "orderchannel germany")
            .await
            .contains("**Germany**'s orders channel")
    );
    assert!(
        s.say(&viktor(), &channel("200"), "order A Par H")
            .await
            .contains("you play France")
    );
    let text = s.say(&anna(), &channel("200"), "order A Mun - Bur").await;
    assert!(text.contains("✅ A Mun - Bur"), "{text}");

    // Everyone ready: the phase runs and its results are posted.
    assert!(s.say(&viktor(), &here, "ready").await.contains("final"));
    assert!(
        s.say(&viktor(), &dm(&viktor()), "order A Par H")
            .await
            .contains("un-ready")
    );
    assert!(s.say(&anna(), &here, "ready").await.contains("processed"));
    let posts = s.bot.announcements().await;
    assert_eq!(posts.len(), 2, "{posts:#?}");
    let results = &posts[0].1;
    assert!(results.text.contains("Spring 1901 Movement"), "{}", results.text);
    assert!(
        results
            .text
            .contains("__France__\nF Bre - Mao\nA Mar S A Par - Bur\nA Par - Bur\n"),
        "{}",
        results.text
    );
    assert!(
        results.text.contains("__England__\nF Edi H *(NMR)*"),
        "powers nobody plays hold: {}",
        results.text
    );
    assert!(results.text.contains("A Mun - Bur *(bounced)*"), "{}", results.text);
    assert_eq!(results.files.len(), 1);
    assert!(posts[1].1.text.contains("now **Fall 1901 Movement**"));

    // An earlier phase's map.
    let r = s.run(&anna(), &here, "map 1").await;
    assert!(r.here[0].text.contains("orders and results"), "{}", r.here[0].text);
    assert_eq!(r.here[0].files.len(), 1);
    assert!(s.say(&anna(), &here, "map 7").await.contains("from 1 to 1"));

    // Deadlines: set by the GM, processed when due.
    assert!(
        s.say(&anna(), &here, "deadline 2h")
            .await
            .contains("only the game master")
    );
    assert!(s.say(&viktor(), &here, "deadline soon").await.contains("say how long"));
    let text = s.say(&viktor(), &here, "deadline every 1d12h").await;
    assert!(text.contains("Each phase gets 1 day 12 hours"), "{text}");
    assert!(
        text.contains("is processed <t:"),
        "the current phase gets one too: {text}"
    );
    s.say(&viktor(), &here, "deadline 2h").await;
    assert!(
        s.bot.announcements().await.is_empty(),
        "the 24h and 6h reminders were already past"
    );

    // A reminder comes once it is due (as if the deadline had been set a
    // day ago, so the 24h and 6h reminders are due now).
    {
        let mut links = s.bot.links.lock().await;
        links.games.get_mut(&id).unwrap().deadline_set = now() - 24 * 3600;
    }
    // Viktor orders all his units, so only Anna gets one, in a DM.
    s.say(&viktor(), &dm(&viktor()), "order A Bur H; F Mao H; A Mar H")
        .await;
    assert!(
        !s.say(&viktor(), &dm(&viktor()), "orders")
            .await
            .contains("Still without orders")
    );
    s.say(&anna(), &dm(&anna()), "order A Mun H").await;
    let posts = s.bot.announcements().await;
    assert_eq!(posts.len(), 1, "one reminder, not one per threshold: {posts:#?}");
    assert_eq!(posts[0].0, Dest::User("2".into()));
    let text = &posts[0].1.text;
    assert!(
        text.contains("Still without orders: ") && text.contains("F Kie"),
        "{text}"
    );
    assert!(!text.contains("A Mun"), "that one is ordered: {text}");
    // Removing an order doesn't bring back a reminder whose time has passed.
    s.say(&viktor(), &dm(&viktor()), "remove A Mar").await;
    assert!(s.bot.announcements().await.is_empty());

    // The game master's .remind is also by DM, and doesn't tell who it went to.
    assert!(s.say(&anna(), &here, "remind").await.contains("only the game master"));
    let to = |r: &Response| r.others.iter().map(|(d, _)| d.clone()).collect::<Vec<_>>();
    let both = s.run(&viktor(), &here, "remind").await;
    assert_eq!(to(&both), [Dest::User("2".into()), Dest::User("1".into())]);
    assert!(
        both.others[1].1.text.contains("Still without orders: A Mar"),
        "{both:#?}"
    );
    s.say(&anna(), &dm(&anna()), "ready").await;
    let one = s.run(&viktor(), &here, "remind").await;
    assert_eq!(to(&one), [Dest::User("1".into())], "ready players aren't reminded");
    assert_eq!(both.here[0].text, one.here[0].text);
    assert!(!one.here[0].text.contains("<@"), "{}", one.here[0].text);
    s.say(&anna(), &dm(&anna()), "unready").await;

    {
        let game = s.game().await;
        let mut g = game.lock().await;
        assert!(g.process_if_overdue(now() + 3 * 3600).unwrap());
        let deadline = g.meta.deadline.unwrap();
        assert!(deadline > now() + 35 * 3600, "the next phase gets 36 hours");
    }
    let posts = s.bot.announcements().await;
    assert!(posts[0].1.text.contains("Fall 1901 Movement"), "{posts:#?}");
}

#[tokio::test]
async fn accounts_link_and_games_are_found() {
    let s = setup();
    let here = channel(CHANNEL);
    assert!(
        s.say(&anna(), &dm(&anna()), "order A Par - Bur")
            .await
            .contains("aren't in any game")
    );
    assert!(s.say(&anna(), &here, "status").await.contains("isn't linked to a game"));

    s.say(&viktor(), &here, "newgame One").await;
    s.say(&viktor(), &channel("300"), "newgame Two").await;
    s.say(&anna(), &here, "join germany").await;
    let text = s.say(&anna(), &here, "games").await;
    assert!(text.contains("One · Germany · waiting for players"), "{text}");
    assert!(text.contains("Two · waiting for players · open: Austria"), "{text}");

    // The GM of two games has to pick one for DMs.
    let text = s.say(&viktor(), &dm(&viktor()), "status").await;
    assert!(text.contains("several games"), "{text}");
    let two = text
        .split(" Two")
        .next()
        .unwrap()
        .rsplit('`')
        .nth(1)
        .unwrap()
        .to_string();
    s.say(&viktor(), &dm(&viktor()), &format!("use {two}")).await;
    assert!(s.say(&viktor(), &dm(&viktor()), "status").await.contains("**Two**"));

    // A website account takes over the account the bot made for anna.
    let state = &s.bot.state;
    state.accounts.lock().await.register("Anna", "secret!").unwrap();
    let code = state.link_codes.lock().await.issue("Anna", 6, 60);
    assert!(
        s.say(&anna(), &dm(&anna()), "link nonsense")
            .await
            .contains("wrong or has expired")
    );
    let r = s.run(&anna(), &here, &format!("link {code}")).await;
    assert!(r.delete);
    assert!(r.here[0].text.contains("you are **Anna**"), "{}", r.here[0].text);
    assert!(
        r.here[0].text.contains("Your games as anna_d are now Anna's"),
        "{}",
        r.here[0].text
    );
    assert!(s.say(&anna(), &here, "status").await.contains("🙋 Germany (Anna)"));

    // A login link for the website.
    let r = s.run(&anna(), &here, "web").await;
    assert!(r.here[0].text.contains("Sent you a login link"));
    let link = &r.dm[0].text;
    assert!(link.contains("as **Anna**"), "{link}");
    let token = link.split("/discord-login/").nth(1).unwrap().split('?').next().unwrap();
    assert_eq!(state.login_links.lock().await.redeem(token).as_deref(), Some("Anna"));

    // Unlinking the main channel stops the posts.
    assert!(s.say(&anna(), &here, "game off").await.contains("only the game master"));
    assert!(s.say(&viktor(), &here, "game off").await.contains("no longer linked"));
    assert!(s.say(&viktor(), &here, "game").await.contains("isn't linked"));
    assert!(!s.bot.links.lock().await.games.values().any(|p| p.channel == CHANNEL));
}

/// `.newgame <map> <name>` picks another variant; nobody can join its
/// neutral power, which isn't listed among the powers to join.
#[tokio::test]
async fn games_on_other_maps_and_neutral_powers() {
    let s = setup();
    copy_dir(
        &Path::new(env!("CARGO_MANIFEST_DIR")).join("variants/rinascimento"),
        &s.root.join("variants/rinascimento"),
    )
    .unwrap();
    let here = channel(CHANNEL);
    let text = s.say(&viktor(), &here, "newgame").await;
    assert!(text.contains("newgame rinascimento Spring Offensive"), "{text}");

    let text = s.say(&viktor(), &here, "newgame Rinascimento Pazzi Conspiracy").await;
    assert!(
        text.contains("**Pazzi Conspiracy**") && text.contains("on Rinascimento"),
        "{text}"
    );
    assert!(
        text.contains("France-Ferrara, Genova") && !text.contains("Neutral"),
        "{text}"
    );
    let text = s.say(&anna(), &here, "join neutral").await;
    assert!(text.contains("Neutral is neutral: nobody plays it"), "{text}");
    s.say(&anna(), &here, "join venezia").await;
    let text = s.say(&viktor(), &here, "status").await;
    assert!(text.contains("🙋 Venezia (anna_d)"), "{text}");
    assert!(
        text.contains("▫️ Neutral (nobody plays it): 3 units that always hold"),
        "{text}"
    );
    {
        let g = s.game().await;
        let g = g.lock().await;
        let summary = g.summary(None);
        assert!(
            !summary.open_powers.contains(&"NEU".to_string()),
            "{:?}",
            summary.open_powers
        );
        let neutral: Vec<String> = g
            .view(None)
            .powers
            .into_iter()
            .filter(|p| p.neutral)
            .map(|p| p.key)
            .collect();
        assert_eq!(neutral, ["NEU"]);
    }

    // Rinascimento's win needs Rome as well, and says who holds it.
    let text = s.say(&viktor(), &here, "centers").await;
    assert!(
        text.contains("To win: 33 of 60 supply centers (55%), including Roma\n"),
        "{text}"
    );
    assert!(
        text.contains("**Stato della Chiesa**: 4 centers (12% of a win) · 4 units · holds Roma\n"),
        "{text}"
    );
    assert!(text.contains("**Turkey**: 0 centers (0% of a win) · 4 units"), "{text}");
    assert!(!text.contains("Neutral"), "nobody plays it: {text}");

    // A game named after a map, with nothing more, is on the standard map.
    let text = s.say(&viktor(), &channel("300"), "newgame Rinascimento").await;
    assert!(
        text.contains("**Rinascimento**") && text.contains("on Standard"),
        "{text}"
    );
}

/// The GM picks the channel and the schedule (before and during the game);
/// players choose how they hear about deadlines.
#[tokio::test]
async fn settings_and_notifications_through_the_bot() {
    let s = setup();
    let here = channel(CHANNEL);
    let main = channel("555");
    let text = s.say(&viktor(), &here, "newgame Lepanto <#555>").await;
    assert!(
        text.contains("**Lepanto**") && text.contains("posted in <#555>"),
        "{text}"
    );
    assert!(text.contains("No deadlines"), "{text}");
    let id = s.game().await.lock().await.meta.id.clone();
    assert_eq!(s.bot.links.lock().await.games[&id].channel, "555");

    s.say(&anna(), &main, "join germany").await;
    s.say(&viktor(), &main, "join france").await;
    assert!(
        s.say(&anna(), &main, "set schedule 24h")
            .await
            .contains("only the game master")
    );
    let text = s.say(&viktor(), &main, "set schedule mon wed fri 20:00").await;
    assert!(text.contains("Phases end on Mon, Wed and Fri at 20:00"), "{text}");
    assert!(
        s.say(&viktor(), &main, "set missed extend 12h x2")
            .await
            .contains("moves 12 hours, up to 2 times")
    );
    assert!(s.say(&viktor(), &main, "set colour blue").await.contains("no setting"));
    assert!(
        s.say(&viktor(), &main, "set reminders 1h 2h 3h 4h 5h 6h")
            .await
            .contains("at most 5")
    );

    // Moving the channel (as on the website: the settings change, the bot follows).
    assert!(
        s.say(&viktor(), &main, "set channel <#777>")
            .await
            .contains("posted in <#777>")
    );
    assert!(s.bot.announcements().await.is_empty());
    assert_eq!(s.bot.links.lock().await.games[&id].channel, "777");
    let other = channel("777");
    s.say(&viktor(), &other, "set channel <#555>").await;
    s.bot.announcements().await;
    assert_eq!(s.bot.links.lock().await.games[&id].channel, "555");
    let text = s.say(&anna(), &main, "settings").await;
    assert!(
        text.contains("12 hours, up to 2 times") && text.contains("<#555>"),
        "{text}"
    );

    // Started: the settings can still change.
    assert!(s.say(&viktor(), &main, "start").await.contains("Phases end on Mon"));
    let posts = s.bot.announcements().await;
    assert!(
        posts.iter().all(|(d, _)| *d == Dest::Channel("555".into())),
        "{posts:#?}"
    );
    assert!(posts[1].1.text.contains("<@1> (France), <@2> (Germany)"), "{posts:#?}");
    let text = s.say(&viktor(), &main, "set schedule every 2d 21:00").await;
    assert!(
        text.contains("Phases end every 2 days at 21:00") && text.contains("ends <t:"),
        "{text}"
    );

    // Each player's own reminders.
    let text = s.say(&anna(), &dm(&anna()), "notify via dm").await;
    assert!(text.contains("Where: in a direct message"), "{text}");
    let text = s.say(&viktor(), &dm(&viktor()), "notify reminders 2h").await;
    assert!(text.contains("Reminders: 2 hours before deadlines"), "{text}");
    assert!(text.contains("In **Lepanto**: reminders 2 hours before"), "{text}");
    assert!(
        s.say(&viktor(), &dm(&viktor()), "notify via pigeon")
            .await
            .contains("via dm")
    );
    s.say(&viktor(), &main, "deadline 90m").await;
    assert!(s.bot.announcements().await.is_empty(), "the deadline was just set");
    s.bot.links.lock().await.games.get_mut(&id).unwrap().deadline_set = now() - 3 * 24 * 3600;
    let posts = s.bot.announcements().await;
    // Both in a DM, though Viktor hears other things in the channel.
    let mut to: Vec<&Dest> = posts.iter().map(|(d, _)| d).collect();
    to.sort_by_key(|d| format!("{d:?}"));
    assert_eq!(to, [&Dest::User("1".into()), &Dest::User("2".into())], "{posts:#?}");
    assert!(posts.iter().all(|(_, p)| p.text.contains("Lepanto")), "{posts:#?}");
    assert!(s.bot.announcements().await.is_empty(), "once each");

    // The deadline passes with nobody's orders in: it moves, and players
    // are told as they chose (Viktor has muted this game).
    let text = s.say(&viktor(), &main, "notify game mute").await;
    assert!(text.contains("In **Lepanto**: muted"), "{text}");
    {
        let game = s.game().await;
        let mut g = game.lock().await;
        let d = g.meta.deadline.unwrap();
        assert!(g.process_if_overdue(d).unwrap());
    }
    let posts = s.bot.announcements().await;
    let alert = posts
        .iter()
        .find(|(d, _)| *d == Dest::Channel("555".into()))
        .expect("posted");
    assert!(
        alert.1.text.contains("viktor (France)") && alert.1.text.contains("deadline moves"),
        "{posts:#?}"
    );
    assert!(!alert.1.text.contains("<@1>"), "muted: {posts:#?}");
    assert!(
        posts
            .iter()
            .any(|(d, p)| *d == Dest::User("2".into()) && p.text.contains("1 of 2")),
        "{posts:#?}"
    );
    assert!(!posts.iter().any(|(d, _)| *d == Dest::User("1".into())));
}

/// Games linked before they had settings keep their channel.
#[tokio::test]
async fn old_channel_links_are_kept() {
    let s = setup();
    s.say(&viktor(), &channel(CHANNEL), "newgame Old").await;
    let id = {
        let game = s.game().await;
        let mut g = game.lock().await;
        g.meta.settings.discord_channel = None;
        g.meta.id.clone()
    };
    s.bot.links.lock().await.games.get_mut(&id).unwrap().from_settings = false;
    s.bot.announcements().await;
    let game = s.game().await;
    assert_eq!(
        game.lock().await.meta.settings.discord_channel.as_deref(),
        Some(CHANNEL)
    );
    assert!(s.bot.links.lock().await.games[&id].from_settings);
}

/// Only the game master deletes a game; its folder is kept in `deleted/`
/// and the bot forgets its channels.
#[tokio::test]
async fn the_gm_deletes_a_game() {
    let s = setup();
    let here = channel(CHANNEL);
    s.say(&viktor(), &here, "newgame Doomed").await;
    s.say(&anna(), &here, "join germany").await;
    let (id, dir) = {
        let game = s.game().await;
        let g = game.lock().await;
        (g.meta.id.clone(), g.dir.clone())
    };
    let text = s.say(&viktor(), &here, "deletegame").await;
    assert!(text.contains(&format!("deletegame {id}")), "{text}");
    assert!(
        s.say(&anna(), &here, &format!("deletegame {id}"))
            .await
            .contains("only the game master")
    );
    let text = s.say(&viktor(), &here, &format!("deletegame {id}")).await;
    assert!(text.contains("Deleted **Doomed**"), "{text}");
    assert!(s.bot.state.games.lock().await.is_empty());
    assert!(!dir.exists());
    let kept: Vec<_> = std::fs::read_dir(s.root.join("deleted")).unwrap().collect();
    assert_eq!(kept.len(), 1);
    let links = s.bot.links.lock().await;
    assert!(links.games.is_empty() && links.channels.is_empty());
    drop(links);
    assert!(s.say(&anna(), &here, "status").await.contains("isn't linked"));
    assert!(s.bot.announcements().await.is_empty());
}

/// A game deleted on the website: the bot drops its channel links too.
#[tokio::test]
async fn games_deleted_on_the_website_are_forgotten() {
    let s = setup();
    s.say(&viktor(), &channel(CHANNEL), "newgame Gone").await;
    let id = s.game().await.lock().await.meta.id.clone();
    s.bot.state.delete_game(&id, "viktor").await.unwrap();
    assert!(s.bot.announcements().await.is_empty());
    assert!(s.bot.links.lock().await.channels.is_empty());
}

/// In winter, a build that isn't ordered (or waived) is an empty order.
#[tokio::test]
async fn reminders_about_builds() {
    let s = setup();
    let here = channel(CHANNEL);
    s.say(&viktor(), &here, "newgame Winter").await;
    s.say(&viktor(), &here, "join france").await;
    s.say(&anna(), &here, "join germany").await;
    s.say(&viktor(), &here, "start").await;
    s.say(&viktor(), &dm(&viktor()), "order A Mar - Spa").await;
    s.say(&viktor(), &here, "process").await;
    s.say(&viktor(), &here, "process").await;

    let r = s.run(&viktor(), &here, "remind").await;
    assert_eq!(r.others.len(), 1, "Germany has nothing to build: {r:#?}");
    assert_eq!(r.others[0].0, Dest::User("1".into()));
    assert!(r.others[0].1.text.contains("Builds left: 1"), "{r:#?}");
    let text = s.say(&viktor(), &dm(&viktor()), "order waive").await;
    assert!(!text.contains("Builds left"), "{text}");
    assert!(s.run(&viktor(), &here, "remind").await.others.is_empty());
}

/// When winter comes, the post says what each power builds or disbands.
#[tokio::test]
async fn winter_lists_builds_and_disbands() {
    let s = setup();
    let here = channel(CHANNEL);
    s.say(&viktor(), &here, "newgame Builds").await;
    s.say(&viktor(), &here, "join france").await;
    s.say(&anna(), &here, "join germany").await;
    s.say(&viktor(), &here, "start").await;
    s.say(&viktor(), &dm(&viktor()), "order A Mar - Spa; A Par - Bur").await;
    s.say(&anna(), &dm(&anna()), "order A Mun - Ruh").await;
    s.say(&viktor(), &here, "process").await;
    let posts = s.bot.announcements().await;
    assert!(
        posts.iter().all(|(_, p)| !p.text.contains("Builds (+)")),
        "only in winter: {posts:#?}"
    );
    s.say(&viktor(), &dm(&viktor()), "order A Bur - Mun").await;
    s.say(&viktor(), &here, "process").await;

    let posts = s.bot.announcements().await;
    let text = &posts
        .iter()
        .find(|(_, p)| p.text.contains("now **Winter 1901 Builds**"))
        .unwrap_or_else(|| panic!("{posts:#?}"))
        .1
        .text;
    assert!(text.contains("\nTo win: 18 of 34 supply centers (53%)\n"), "{text}");
    assert!(
        text.contains("\n**France**: 5 centers (28% of a win) · 3 units · **+2**\n"),
        "Spa and Mun, first with the most centers: {text}"
    );
    assert!(
        text.contains("\n**Germany**: 2 centers (11% of a win) · 3 units · **-1**\n"),
        "lost Mun: {text}"
    );
    assert!(
        text.contains("\n**England**: 3 centers (17% of a win) · 3 units · 0\n"),
        "{text}"
    );
    assert!(text.contains("This winter: + builds, - disbands"), "{text}");
    let france = text.find("**France**").unwrap();
    assert!(
        text[..france].find("**Russia**").is_none(),
        "most centers first: {text}"
    );

    // Anyone can ask for the same any time, from the channel or a DM.
    let text = s.say(&anna(), &here, "centers").await;
    assert!(text.contains("📊 **Builds**, Winter 1901 Builds"), "{text}");
    assert!(
        text.contains("**Germany**: 2 centers (11% of a win) · 3 units · **-1**"),
        "{text}"
    );
    s.say(&viktor(), &dm(&viktor()), "order waive; waive").await;
    s.say(&anna(), &dm(&anna()), "order disband A Ruh").await;
    s.say(&viktor(), &here, "process").await;
    let text = s.say(&anna(), &dm(&anna()), "sc").await;
    assert!(text.contains("Spring 1902 Movement"), "{text}");
    assert!(
        text.ends_with("\n**Germany**: 2 centers (11% of a win) · 2 units"),
        "builds only in winter: {text}"
    );
    assert!(!text.contains("This winter"), "{text}");
}
