//! Dorkplomacy web server.
//!
//! Configuration is read from the environment:
//!
//! | Variable              | Default          | Meaning                                              |
//! |-----------------------|------------------|------------------------------------------------------|
//! | `DORK_ADDR`           | `127.0.0.1:3000` | where to listen (`0.0.0.0:3000` for everyone)        |
//! | `DORK_DATA`           | `.`              | folder with `variants/`, `games/`, `users.json`      |
//! | `DORK_ASSETS`         | `assets`         | the web pages                                        |
//! | `DORK_PUBLIC_URL`     | none             | the website's address for players, for links; when   |
//! |                       |                  | it starts with `https://` the login cookie is `Secure` |
//! | `DORK_DISCORD_TOKEN`  | none             | the Discord bot's token (unset: no bot)              |
//! | `DORK_DISCORD_PREFIX` | `.`              | what the bot's commands start with                   |

mod discord;
mod game;
mod storage;
mod variant;
mod web;

use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

#[tokio::main]
async fn main() {
    let env = |name: &str, default: &str| std::env::var(name).unwrap_or_else(|_| default.to_string());
    let set = |name: &str| std::env::var(name).ok().filter(|v| !v.trim().is_empty());
    let addr = env("DORK_ADDR", "127.0.0.1:3000");
    let data = PathBuf::from(env("DORK_DATA", "."));
    let assets = PathBuf::from(env("DORK_ASSETS", "assets"));
    let discord = set("DORK_DISCORD_TOKEN").map(|token| discord::Config {
        token: token.trim().to_string(),
        prefix: set("DORK_DISCORD_PREFIX").unwrap_or_else(|| ".".to_string()),
        public_url: set("DORK_PUBLIC_URL"),
    });

    let secure_cookies = set("DORK_PUBLIC_URL").is_some_and(|u| u.trim().starts_with("https://"));
    let state = match web::AppState::load(data.clone(), discord.as_ref().map(|c| c.prefix.clone())) {
        Ok(state) => Arc::new(web::AppState { secure_cookies, ..state }),
        Err(e) => {
            eprintln!("can't load the data in {}: {e}", data.display());
            std::process::exit(1);
        }
    };
    let variants = variant::list(&data.join("variants"));
    println!(
        "{} variant(s): {}",
        variants.len(),
        variants.iter().map(|v| v.id.as_str()).collect::<Vec<_>>().join(", ")
    );
    println!("{} game(s) loaded", state.games.lock().await.len());

    tokio::spawn(deadlines(Arc::clone(&state)));
    match discord {
        Some(config) => {
            if config.public_url.is_none() {
                println!("note: DORK_PUBLIC_URL is not set, so the Discord bot can't send links to the website");
            }
            tokio::spawn(discord::run(Arc::clone(&state), config));
        }
        None => println!("DORK_DISCORD_TOKEN is not set, so there is no Discord bot"),
    }

    let app = web::router(state, assets);
    let listener = match tokio::net::TcpListener::bind(&addr).await {
        Ok(l) => l,
        Err(e) => {
            eprintln!("can't listen on {addr}: {e}");
            std::process::exit(1);
        }
    };
    println!("Dorkplomacy is running at http://{addr}");
    if secure_cookies {
        println!("DORK_PUBLIC_URL is https, so the login cookie is Secure: log in through that address");
    }
    if let Err(e) = axum::serve(listener, app)
        .with_graceful_shutdown(async {
            let _ = tokio::signal::ctrl_c().await;
        })
        .await
    {
        eprintln!("server error: {e}");
    }
}

/// Processes every phase whose deadline has passed.
async fn deadlines(state: Arc<web::AppState>) {
    loop {
        tokio::time::sleep(Duration::from_secs(15)).await;
        let games: Vec<_> = state.games.lock().await.values().cloned().collect();
        for game in games {
            let mut g = game.lock().await;
            match g.process_if_overdue(storage::now()) {
                Ok(true) => state.changed.notify_one(),
                Ok(false) => {}
                Err(e) => eprintln!("game {}: can't process at the deadline: {e}", g.meta.id),
            }
        }
    }
}
