//! The HTTP side: a JSON API under `/api`, SVG maps, and the static pages in
//! `assets/`.

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::{Arc, OnceLock};
use std::time::Instant;

use axum::extract::{FromRequestParts, Path, Query, State};
use axum::http::request::Parts;
use axum::http::{HeaderMap, HeaderValue, StatusCode, header};
use axum::response::{IntoResponse, Redirect, Response};
use axum::routing::{get, post};
use axum::{Json, Router};
use dorkplomacy_engine::{OrderError, PhaseOptions};
use serde::{Deserialize, Serialize};
use tokio::sync::{Mutex, Notify};
use tower_http::services::ServeDir;
use tower_http::set_header::SetResponseHeader;

use crate::discord::ChannelChoice;
use crate::game::settings::NotifyPrefs;
use crate::game::{GameEntry, GameSummary, GameView, PositionEdit, PowerOrders, ResultsFile, Settings, load_all};
use crate::storage::{Accounts, LoginAttempts, Tickets, now, read_json};
use crate::variant::{self, VariantInfo};

const COOKIE: &str = "dork_session";

pub struct AppState {
    pub data: PathBuf,
    pub accounts: Mutex<Accounts>,
    /// Wrong passwords lately, to slow down guessing.
    pub login_attempts: Mutex<LoginAttempts>,
    pub games: Mutex<HashMap<String, Arc<Mutex<GameEntry>>>>,
    /// Poked whenever a game starts or a phase is processed, so the Discord
    /// bot can post about it straight away.
    pub changed: Notify,
    /// Codes for linking a Discord account to a website account.
    pub link_codes: Mutex<Tickets>,
    /// One-time login links the Discord bot sends.
    pub login_links: Mutex<Tickets>,
    /// The Discord bot's command prefix, if the bot is running.
    pub discord_prefix: Option<String>,
    /// The bot's connection to Discord, once it has logged in.
    pub discord: OnceLock<Arc<serenity::all::Http>>,
    /// Mark the session cookie `Secure` (the site is served over HTTPS).
    pub secure_cookies: bool,
}

impl AppState {
    pub fn load(data: PathBuf, discord_prefix: Option<String>) -> Result<AppState, String> {
        let accounts = Accounts::load(&data)?;
        let games = load_all(&data.join("games"))
            .into_iter()
            .map(|g| (g.meta.id.clone(), Arc::new(Mutex::new(g))))
            .collect();
        Ok(AppState {
            data,
            accounts: Mutex::new(accounts),
            login_attempts: Mutex::default(),
            games: Mutex::new(games),
            changed: Notify::new(),
            link_codes: Mutex::default(),
            login_links: Mutex::default(),
            discord_prefix,
            discord: OnceLock::new(),
            secure_cookies: false,
        })
    }

    pub fn variants(&self) -> PathBuf {
        self.data.join("variants")
    }

    /// The game master deletes a game (see [`GameEntry::delete`]); deleted
    /// games go to `deleted/` in the data folder. Returns its name.
    pub async fn delete_game(&self, id: &str, user: &str) -> Result<String, ApiError> {
        let game = self.game(id).await?;
        let name = {
            let mut g = game.lock().await;
            g.delete(user, &self.data.join("deleted"))?;
            g.meta.name.clone()
        };
        self.games.lock().await.remove(id);
        self.changed.notify_one();
        Ok(name)
    }

    pub async fn game(&self, id: &str) -> Result<Arc<Mutex<GameEntry>>, ApiError> {
        self.games
            .lock()
            .await
            .get(id)
            .cloned()
            .ok_or_else(|| ApiError::not_found("no such game"))
    }
}

type Shared = Arc<AppState>;

pub fn router(state: Shared, assets: PathBuf) -> Router {
    Router::new()
        .route("/api/me", get(me))
        .route("/api/register", post(register))
        .route("/api/login", post(login))
        .route("/api/logout", post(logout))
        .route("/api/variants", get(variants))
        .route("/api/games", get(list_games).post(create_game))
        .route("/api/games/{id}", get(game_view).delete(delete_game))
        .route("/api/games/{id}/join", post(join))
        .route("/api/games/{id}/leave", post(leave))
        .route("/api/games/{id}/start", post(start))
        .route("/api/games/{id}/orders", get(my_orders).post(submit_orders))
        .route("/api/games/{id}/options", get(options))
        .route("/api/games/{id}/ready", post(ready))
        .route("/api/games/{id}/process", post(process))
        .route("/api/games/{id}/deadline", post(deadline))
        .route("/api/games/{id}/settings", post(set_settings))
        .route("/api/games/{id}/resume", post(resume))
        .route("/api/discord/channels", get(discord_channels))
        .route("/api/me/notify", get(my_notify).post(set_my_notify))
        .route("/api/discord/link", post(discord_link_code))
        .route("/discord-login/{token}", get(discord_login))
        .route("/api/games/{id}/sandbox", get(sandbox_orders))
        .route("/api/games/{id}/position", post(set_position))
        .route("/api/games/{id}/rewind", post(rewind))
        .route("/api/games/{id}/base.svg", get(base_svg))
        .route("/api/games/{id}/overlay", get(overlay))
        .route("/api/games/{id}/map.svg", get(map_svg))
        .route("/api/games/{id}/phases/{n}", get(phase))
        .route("/api/games/{id}/phases/{n}/map.svg", get(phase_svg))
        // Browsers check for a newer version of the pages and scripts each
        // time, so everyone gets an update as soon as it is installed.
        .fallback_service(SetResponseHeader::if_not_present(
            ServeDir::new(assets),
            header::CACHE_CONTROL,
            HeaderValue::from_static("no-cache"),
        ))
        .with_state(state)
}

// ----- Errors and users ---------------------------------------------------------

#[derive(Debug)]
pub struct ApiError {
    status: StatusCode,
    pub message: String,
}

impl ApiError {
    fn bad(message: impl Into<String>) -> Self {
        ApiError {
            status: StatusCode::BAD_REQUEST,
            message: message.into(),
        }
    }

    fn not_found(message: impl Into<String>) -> Self {
        ApiError {
            status: StatusCode::NOT_FOUND,
            message: message.into(),
        }
    }

    fn unauthorized() -> Self {
        ApiError {
            status: StatusCode::UNAUTHORIZED,
            message: "log in first".into(),
        }
    }

    fn too_many_logins(seconds: u64) -> Self {
        let s = if seconds == 1 { "" } else { "s" };
        ApiError {
            status: StatusCode::TOO_MANY_REQUESTS,
            message: format!("too many wrong passwords: try again in {seconds} second{s}"),
        }
    }
}

impl From<String> for ApiError {
    fn from(message: String) -> Self {
        ApiError::bad(message)
    }
}

impl IntoResponse for ApiError {
    fn into_response(self) -> Response {
        #[derive(Serialize)]
        struct Body {
            error: String,
        }
        (self.status, Json(Body { error: self.message })).into_response()
    }
}

type ApiResult<T> = Result<T, ApiError>;

fn session_token(headers: &HeaderMap) -> Option<String> {
    headers
        .get_all(header::COOKIE)
        .iter()
        .filter_map(|v| v.to_str().ok())
        .flat_map(|v| v.split(';'))
        .filter_map(|c| c.trim().split_once('='))
        .find(|(k, _)| *k == COOKIE)
        .map(|(_, v)| v.to_string())
}

/// The logged-in user; rejects the request if there is none.
pub struct User(pub String);

/// The logged-in user, if any.
pub struct MaybeUser(pub Option<String>);

impl FromRequestParts<Shared> for MaybeUser {
    type Rejection = ApiError;

    async fn from_request_parts(parts: &mut Parts, state: &Shared) -> Result<Self, ApiError> {
        let Some(token) = session_token(&parts.headers) else {
            return Ok(MaybeUser(None));
        };
        Ok(MaybeUser(
            state.accounts.lock().await.user_for(&token).map(str::to_string),
        ))
    }
}

impl FromRequestParts<Shared> for User {
    type Rejection = ApiError;

    async fn from_request_parts(parts: &mut Parts, state: &Shared) -> Result<Self, ApiError> {
        let MaybeUser(user) = MaybeUser::from_request_parts(parts, state).await?;
        user.map(User).ok_or_else(ApiError::unauthorized)
    }
}

fn session_cookie(s: &AppState, token: &str, max_age: u64) -> HeaderMap {
    let mut headers = HeaderMap::new();
    let secure = if s.secure_cookies { "; Secure" } else { "" };
    let value = format!("{COOKIE}={token}; Path=/; HttpOnly; SameSite=Lax; Max-Age={max_age}{secure}");
    headers.insert(header::SET_COOKIE, HeaderValue::from_str(&value).expect("ascii"));
    headers
}

// ----- Accounts -------------------------------------------------------------------

#[derive(Serialize)]
struct Me {
    user: String,
}

#[derive(Serialize)]
struct MeDetails {
    user: String,
    /// Whether a Discord account is linked.
    discord: bool,
    /// The bot's command prefix, if there is a bot.
    discord_prefix: Option<String>,
}

#[derive(Deserialize)]
struct Credentials {
    username: String,
    password: String,
}

async fn me(State(s): State<Shared>, User(user): User) -> Json<MeDetails> {
    let discord = s.accounts.lock().await.discord_of(&user).is_some();
    Json(MeDetails {
        user,
        discord,
        discord_prefix: s.discord_prefix.clone(),
    })
}

async fn register(State(s): State<Shared>, Json(c): Json<Credentials>) -> ApiResult<impl IntoResponse> {
    let username = c.username.trim();
    let token = s.accounts.lock().await.register(username, &c.password)?;
    Ok((
        session_cookie(&s, &token, 60 * 60 * 24 * 365),
        Json(Me {
            user: username.to_string(),
        }),
    ))
}

async fn login(State(s): State<Shared>, Json(c): Json<Credentials>) -> ApiResult<impl IntoResponse> {
    let name = c.username.trim();
    let (user, token) = {
        // Locked until the password is checked, so that many tries sent at
        // once are still counted one by one.
        let mut attempts = s.login_attempts.lock().await;
        if let Some(seconds) = attempts.wait(name, Instant::now()) {
            return Err(ApiError::too_many_logins(seconds));
        }
        let result = s.accounts.lock().await.login(name, &c.password);
        match &result {
            Ok(_) => attempts.succeeded(name),
            Err(_) => attempts.failed(name, Instant::now()),
        }
        result?
    };
    Ok((session_cookie(&s, &token, 60 * 60 * 24 * 365), Json(Me { user })))
}

#[derive(Serialize)]
struct LinkCode {
    code: String,
}

/// A code the user sends the Discord bot (`.link CODE`) to link their
/// Discord account to this one.
async fn discord_link_code(State(s): State<Shared>, User(user): User) -> ApiResult<Json<LinkCode>> {
    if s.discord_prefix.is_none() {
        return Err(ApiError::bad("this server has no Discord bot"));
    }
    let code = s.link_codes.lock().await.issue(&user, 6, 15 * 60);
    Ok(Json(LinkCode { code }))
}

#[derive(Deserialize)]
struct LoginQuery {
    game: Option<String>,
}

/// Where a login link from the Discord bot leads: logs in and goes to the
/// lobby (or to `?game=`).
async fn discord_login(
    State(s): State<Shared>,
    Path(token): Path<String>,
    Query(q): Query<LoginQuery>,
) -> ApiResult<impl IntoResponse> {
    let user =
        s.login_links.lock().await.redeem(&token).ok_or_else(|| {
            ApiError::bad("this login link has expired or was already used: ask the bot for a new one")
        })?;
    let session = s.accounts.lock().await.new_session(&user)?;
    let to = match q.game.filter(|g| g.chars().all(|c| c.is_ascii_alphanumeric())) {
        Some(game) => format!("/game.html?id={game}"),
        None => "/".to_string(),
    };
    Ok((session_cookie(&s, &session, 60 * 60 * 24 * 365), Redirect::to(&to)))
}

async fn logout(State(s): State<Shared>, headers: HeaderMap) -> ApiResult<impl IntoResponse> {
    if let Some(token) = session_token(&headers) {
        s.accounts.lock().await.logout(&token)?;
    }
    Ok((session_cookie(&s, "", 0), StatusCode::NO_CONTENT))
}

// ----- Lobby ----------------------------------------------------------------------

async fn variants(State(s): State<Shared>) -> Json<Vec<VariantInfo>> {
    Json(variant::list(&s.variants()))
}

async fn list_games(State(s): State<Shared>, MaybeUser(user): MaybeUser) -> Json<Vec<GameSummary>> {
    let games: Vec<_> = s.games.lock().await.values().cloned().collect();
    let mut list = Vec::new();
    for g in games {
        list.push(g.lock().await.summary(user.as_deref()));
    }
    list.sort_by(|a, b| b.created.cmp(&a.created));
    Json(list)
}

#[derive(Deserialize)]
struct NewGame {
    name: String,
    #[serde(default)]
    variant: String,
    /// A sandbox instead of a normal game.
    #[serde(default)]
    sandbox: bool,
    /// For a sandbox: start from another game's position.
    #[serde(default)]
    from: Option<FromGame>,
    /// For a normal game (the defaults if left out).
    #[serde(default)]
    settings: Option<Settings>,
}

#[derive(Deserialize)]
struct FromGame {
    game: String,
    /// 0 for the current position, n for just before the nth phase was processed.
    #[serde(default)]
    phase: usize,
}

#[derive(Serialize)]
struct Created {
    id: String,
}

async fn create_game(State(s): State<Shared>, User(user): User, Json(new): Json<NewGame>) -> ApiResult<Json<Created>> {
    let games = s.data.join("games");
    let entry = match (new.sandbox, new.from) {
        (false, _) => {
            let settings = new.settings.unwrap_or_default();
            if let Some(channel) = &settings.discord_channel {
                check_channel(&s, &user, channel).await?;
            }
            GameEntry::create_with(&games, &s.variants(), &new.variant, &new.name, &user, settings)?
        }
        (true, None) => {
            if !variant::valid_id(&new.variant) || !s.variants().join(&new.variant).is_dir() {
                return Err(ApiError::bad(format!("no variant {}", new.variant)));
            }
            let art = s.variants().join(&new.variant);
            GameEntry::create_sandbox(&games, &art, &new.variant, &new.name, &user, None)?
        }
        (true, Some(from)) => {
            // Copy what is needed, so the two games are never locked at once.
            let (art, variant, start) = {
                let source = s.game(&from.game).await?;
                let g = source.lock().await;
                (g.variant_dir(), g.meta.variant.clone(), g.position_at(from.phase)?)
            };
            GameEntry::create_sandbox(&games, &art, &variant, &new.name, &user, Some(start))?
        }
    };
    let id = entry.meta.id.clone();
    s.games.lock().await.insert(id.clone(), Arc::new(Mutex::new(entry)));
    Ok(Json(Created { id }))
}

async fn game_view(
    State(s): State<Shared>,
    Path(id): Path<String>,
    MaybeUser(user): MaybeUser,
) -> ApiResult<Json<GameView>> {
    let game = s.game(&id).await?;
    let g = game.lock().await;
    Ok(Json(g.view(user.as_deref())))
}

#[derive(Deserialize)]
struct JoinBody {
    power: String,
}

async fn join(
    State(s): State<Shared>,
    Path(id): Path<String>,
    User(user): User,
    Json(body): Json<JoinBody>,
) -> ApiResult<Json<GameView>> {
    let game = s.game(&id).await?;
    let mut g = game.lock().await;
    g.join(&user, &body.power)?;
    Ok(Json(g.view(Some(&user))))
}

async fn leave(State(s): State<Shared>, Path(id): Path<String>, User(user): User) -> ApiResult<Json<GameView>> {
    let game = s.game(&id).await?;
    let mut g = game.lock().await;
    g.leave(&user)?;
    Ok(Json(g.view(Some(&user))))
}

async fn start(State(s): State<Shared>, Path(id): Path<String>, User(user): User) -> ApiResult<Json<GameView>> {
    let game = s.game(&id).await?;
    let mut g = game.lock().await;
    g.start(&user)?;
    s.changed.notify_one();
    Ok(Json(g.view(Some(&user))))
}

// ----- Orders -----------------------------------------------------------------------

#[derive(Serialize)]
struct MyOrders {
    /// In standard notation, one per line.
    orders: Vec<String>,
    ready: bool,
    /// The order layer of the map: the position with these orders.
    overlay: String,
}

#[derive(Serialize)]
struct AcceptedOrder {
    line: usize,
    order: String,
}

#[derive(Serialize)]
struct SubmitResult {
    accepted: Vec<AcceptedOrder>,
    errors: Vec<OrderError>,
    #[serde(flatten)]
    now: MyOrders,
}

/// `power` picks the power in a sandbox; elsewhere it is the user's own.
fn my_orders_of(g: &GameEntry, user: &str, power: Option<&str>) -> MyOrders {
    let power = if g.meta.sandbox {
        power.and_then(|k| g.power(k))
    } else {
        g.power_of(user)
    };
    MyOrders {
        orders: power.map(|p| g.game.orders_of(p)).unwrap_or_default(),
        ready: power.is_some_and(|p| g.meta.ready.contains(g.key(p))),
        overlay: g.renderer.overlay(&g.scene_for(Some(user))),
    }
}

#[derive(Deserialize)]
struct PowerQuery {
    power: Option<String>,
}

async fn my_orders(
    State(s): State<Shared>,
    Path(id): Path<String>,
    User(user): User,
    Query(q): Query<PowerQuery>,
) -> ApiResult<Json<MyOrders>> {
    let game = s.game(&id).await?;
    let g = game.lock().await;
    Ok(Json(my_orders_of(&g, &user, q.power.as_deref())))
}

#[derive(Deserialize)]
struct OrdersBody {
    text: String,
    /// Which power the orders are for (needed in a sandbox).
    #[serde(default)]
    power: Option<String>,
}

async fn submit_orders(
    State(s): State<Shared>,
    Path(id): Path<String>,
    User(user): User,
    Json(body): Json<OrdersBody>,
) -> ApiResult<Json<SubmitResult>> {
    if body.text.len() > 20_000 {
        return Err(ApiError::bad("that is a lot of orders"));
    }
    let game = s.game(&id).await?;
    let mut g = game.lock().await;
    let submission = g.submit(&user, body.power.as_deref(), &body.text)?;
    Ok(Json(SubmitResult {
        accepted: submission
            .accepted
            .into_iter()
            .map(|a| AcceptedOrder {
                line: a.line,
                order: a.order,
            })
            .collect(),
        errors: submission.errors,
        now: my_orders_of(&g, &user, body.power.as_deref()),
    }))
}

async fn options(
    State(s): State<Shared>,
    Path(id): Path<String>,
    User(user): User,
    Query(q): Query<PowerQuery>,
) -> ApiResult<Json<PhaseOptions>> {
    let game = s.game(&id).await?;
    let g = game.lock().await;
    Ok(Json(g.options(&user, q.power.as_deref())?))
}

// ----- Sandbox ----------------------------------------------------------------------

#[derive(Serialize)]
struct SandboxOrders {
    /// Power key to its orders and options.
    powers: std::collections::BTreeMap<String, PowerOrders>,
    overlay: String,
}

async fn sandbox_orders(
    State(s): State<Shared>,
    Path(id): Path<String>,
    User(user): User,
) -> ApiResult<Json<SandboxOrders>> {
    let game = s.game(&id).await?;
    let g = game.lock().await;
    Ok(Json(SandboxOrders {
        powers: g.sandbox_orders(&user)?,
        overlay: g.renderer.overlay(&g.scene_for(Some(&user))),
    }))
}

async fn set_position(
    State(s): State<Shared>,
    Path(id): Path<String>,
    User(user): User,
    Json(edit): Json<PositionEdit>,
) -> ApiResult<Json<GameView>> {
    if edit.units.len() > 500 || edit.centers.len() > 500 {
        return Err(ApiError::bad("that is a big board"));
    }
    let game = s.game(&id).await?;
    let mut g = game.lock().await;
    g.set_position(&user, &edit)?;
    Ok(Json(g.view(Some(&user))))
}

#[derive(Deserialize)]
struct RewindBody {
    phase: usize,
}

async fn rewind(
    State(s): State<Shared>,
    Path(id): Path<String>,
    User(user): User,
    Json(body): Json<RewindBody>,
) -> ApiResult<Json<GameView>> {
    let game = s.game(&id).await?;
    let mut g = game.lock().await;
    g.rewind(&user, body.phase)?;
    Ok(Json(g.view(Some(&user))))
}

#[derive(Deserialize)]
struct ReadyBody {
    ready: bool,
}

#[derive(Serialize)]
struct Processed {
    processed: bool,
}

async fn ready(
    State(s): State<Shared>,
    Path(id): Path<String>,
    User(user): User,
    Json(body): Json<ReadyBody>,
) -> ApiResult<Json<Processed>> {
    let game = s.game(&id).await?;
    let mut g = game.lock().await;
    let processed = g.set_ready(&user, body.ready)?;
    if processed {
        s.changed.notify_one();
    }
    Ok(Json(Processed { processed }))
}

async fn process(State(s): State<Shared>, Path(id): Path<String>, User(user): User) -> ApiResult<Json<Processed>> {
    let game = s.game(&id).await?;
    let mut g = game.lock().await;
    g.force_process(&user)?;
    s.changed.notify_one();
    Ok(Json(Processed { processed: true }))
}

#[derive(Deserialize)]
struct DeadlineBody {
    /// Hours from now until this phase's deadline; `null` for none.
    #[serde(default)]
    hours: Option<f64>,
    /// Set the length of every new phase instead, in hours (`null`: no
    /// deadlines).
    #[serde(default)]
    every_phase: bool,
}

async fn deadline(
    State(s): State<Shared>,
    Path(id): Path<String>,
    User(user): User,
    Json(body): Json<DeadlineBody>,
) -> ApiResult<Json<GameView>> {
    let seconds = match body.hours {
        Some(h) if h.is_finite() && h > 0.0 && h <= 24.0 * 365.0 => Some((h * 3600.0).round() as u64),
        Some(_) => return Err(ApiError::bad("give a number of hours, up to a year")),
        None => None,
    };
    let game = s.game(&id).await?;
    let mut g = game.lock().await;
    if body.every_phase {
        g.set_phase_length(&user, seconds)?;
    } else {
        g.set_deadline(&user, seconds.map(|d| now() + d))?;
    }
    Ok(Json(g.view(Some(&user))))
}

async fn delete_game(State(s): State<Shared>, Path(id): Path<String>, User(user): User) -> ApiResult<StatusCode> {
    s.delete_game(&id, &user).await?;
    Ok(StatusCode::NO_CONTENT)
}

/// The game master changes the settings, before or during the game.
async fn set_settings(
    State(s): State<Shared>,
    Path(id): Path<String>,
    User(user): User,
    Json(settings): Json<Settings>,
) -> ApiResult<Json<GameView>> {
    let game = s.game(&id).await?;
    let old_channel = game.lock().await.meta.settings.discord_channel.clone();
    if let Some(channel) = settings
        .discord_channel
        .as_ref()
        .filter(|c| Some(*c) != old_channel.as_ref())
    {
        check_channel(&s, &user, channel).await?;
    }
    let mut g = game.lock().await;
    g.set_settings(&user, settings)?;
    s.changed.notify_one();
    Ok(Json(g.view(Some(&user))))
}

async fn resume(State(s): State<Shared>, Path(id): Path<String>, User(user): User) -> ApiResult<Json<GameView>> {
    let game = s.game(&id).await?;
    let mut g = game.lock().await;
    g.resume(&user)?;
    s.changed.notify_one();
    Ok(Json(g.view(Some(&user))))
}

/// The Discord channels `user` can have a game posted in: those of the
/// servers both they (their linked Discord account) and the bot are in.
async fn channels_of(s: &AppState, user: &str) -> Vec<ChannelChoice> {
    let Some(http) = s.discord.get() else {
        return Vec::new();
    };
    let Some(discord) = s.accounts.lock().await.discord_of(user).map(str::to_string) else {
        return Vec::new();
    };
    crate::discord::channels_for(http, &discord).await
}

async fn check_channel(s: &AppState, user: &str, channel: &str) -> Result<(), ApiError> {
    if channels_of(s, user).await.iter().any(|c| c.id == channel) {
        Ok(())
    } else {
        Err(ApiError::bad(
            "the bot can't post in that channel for you (link your Discord account, and pick a channel of a server you are both in)",
        ))
    }
}

async fn discord_channels(State(s): State<Shared>, User(user): User) -> Json<Vec<ChannelChoice>> {
    Json(channels_of(&s, &user).await)
}

async fn my_notify(State(s): State<Shared>, User(user): User) -> Json<NotifyView> {
    let prefs = s.accounts.lock().await.notify_of(&user);
    Json(NotifyView {
        text: prefs.describe(),
        prefs,
    })
}

async fn set_my_notify(
    State(s): State<Shared>,
    User(user): User,
    Json(prefs): Json<NotifyPrefs>,
) -> ApiResult<Json<NotifyView>> {
    s.accounts.lock().await.set_notify(&user, prefs.clone())?;
    Ok(Json(NotifyView {
        text: prefs.describe(),
        prefs,
    }))
}

#[derive(Serialize)]
struct NotifyView {
    prefs: NotifyPrefs,
    /// The preferences in words.
    text: Vec<String>,
}

// ----- Maps -----------------------------------------------------------------------------

fn svg(body: String) -> Response {
    (
        [
            (header::CONTENT_TYPE, "image/svg+xml; charset=utf-8"),
            (header::CACHE_CONTROL, "no-cache"),
        ],
        body,
    )
        .into_response()
}

async fn base_svg(State(s): State<Shared>, Path(id): Path<String>) -> ApiResult<Response> {
    let game = s.game(&id).await?;
    let g = game.lock().await;
    Ok(svg(g.renderer.base_svg().to_string()))
}

/// The order layer for the current position with the viewer's own orders.
async fn overlay(State(s): State<Shared>, Path(id): Path<String>, MaybeUser(user): MaybeUser) -> ApiResult<Response> {
    let game = s.game(&id).await?;
    let g = game.lock().await;
    Ok(svg(g.renderer.overlay(&g.scene_for(user.as_deref()))))
}

async fn map_svg(State(s): State<Shared>, Path(id): Path<String>, MaybeUser(user): MaybeUser) -> ApiResult<Response> {
    let game = s.game(&id).await?;
    let g = game.lock().await;
    Ok(svg(g.renderer.svg(&g.scene_for(user.as_deref()))))
}

#[derive(Serialize)]
struct PhaseDetails {
    #[serde(flatten)]
    results: ResultsFile,
    orders: String,
}

async fn phase(State(s): State<Shared>, Path((id, n)): Path<(String, usize)>) -> ApiResult<Json<PhaseDetails>> {
    let game = s.game(&id).await?;
    let dir = game
        .lock()
        .await
        .phase_dir(n)
        .ok_or_else(|| ApiError::not_found("no such phase"))?;
    Ok(Json(PhaseDetails {
        results: read_json(&dir.join("results.json"))?,
        orders: std::fs::read_to_string(dir.join("orders.txt")).unwrap_or_default(),
    }))
}

async fn phase_svg(State(s): State<Shared>, Path((id, n)): Path<(String, usize)>) -> ApiResult<Response> {
    let game = s.game(&id).await?;
    let dir = game
        .lock()
        .await
        .phase_dir(n)
        .ok_or_else(|| ApiError::not_found("no such phase"))?;
    let text = std::fs::read_to_string(dir.join("orders.svg")).map_err(|e| ApiError::not_found(e.to_string()))?;
    Ok(svg(text))
}
