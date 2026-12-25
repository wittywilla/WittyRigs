// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors

//! The module's own routes (api.json), which the apps and the pages call as the person looking.
//! Each gets who is asking from the host's call, and the administrator's settings from the host.

use crate::{
    app::{App, Tuning},
    fail::{Fail, Res},
    library::Hosts,
    rigs::{DevicePin, Update},
    settings::{Settings, Who},
    sources,
    store::Store,
    ways::Device,
};
use bytes::Bytes;
use serde::{Deserialize, Serialize};
use serde_json::json;
use std::sync::{Arc, OnceLock};
use witty::{
    Cx,
    host::PortRangeProtocol,
    module::{Event, SourceAnswer, SourceRequest, Uninstall},
    web::{IntoResponse, Path, Query, Response, Router, StatusCode, get, header, patch, post},
};
use wittycouch::play::{MAX_PLAY_BODY, PlayRequest};

static APP: OnceLock<Arc<App>> = OnceLock::new();
/// The note that UDP isn't granted is made once.
static UDP_NOTE: std::sync::Once = std::sync::Once::new();

/// The module's state, made the first time something needs it.
pub fn app() -> Res<Arc<App>> {
    if let Some(a) = APP.get() {
        return Ok(a.clone());
    }
    let busy = || Fail::new(503, "WittyRigs can't reach its data right now");
    let dir = witty::data().ok_or_else(|| {
        eprintln!("wittyrigs: no data folder (WITTY_DATA): it needs the data capability");
        busy()
    })?;
    let store = Store::open(&dir).map_err(|e| {
        eprintln!("wittyrigs: its list of PCs can't be opened: {e}");
        busy()
    })?;
    let made = App::new(dir, store, wittycouch::relay::real_launcher(), Tuning::default());
    Ok(APP.get_or_init(|| made).clone())
}

/// Whether anything is going on that nobody is waiting for.
pub fn busy() -> bool {
    APP.get().is_some_and(|a| a.busy())
}

/// The settings an administrator left.
pub async fn settings_of(cx: &Cx) -> Settings {
    let mut set = match cx.host().get_settings().await {
        Ok(s) => Settings::from_host(&s),
        Err(e) => {
            eprintln!("wittyrigs: settings: {e}");
            Settings::default()
        }
    };
    set.away = cx.away();
    match cx.host().grants().await {
        Ok(g) => {
            set.media_port = g.port("network.listen.lan", PortRangeProtocol::Udp);
            if set.media_port.is_none() {
                UDP_NOTE.call_once(|| eprintln!("wittyrigs: streams: UDP isn't granted, so games can't play in the page."));
            }
        }
        Err(e) => eprintln!("wittyrigs: grants: {e}"),
    }
    set
}

/// The host, as the module and as the person.
pub fn hosts_of(cx: &Cx) -> Hosts {
    Hosts { module: cx.host_as_module().clone(), me: cx.host().clone() }
}

/// Who is asking, and the module's state; PCs whose library went while the module wasn't running
/// are looked for the first time.
pub(crate) async fn gate(cx: &Cx) -> Res<(Arc<App>, Who, Hosts)> {
    let who = cx.person().map(Who::of).ok_or_else(|| Fail::new(401, "Sign in first."))?;
    let a = app()?;
    if !who.allowed() {
        return Err(Fail::new(403, "Games aren't turned on for this account."));
    }
    let h = hosts_of(cx);
    if a.first_use() {
        a.reconcile(&h.module).await;
    }
    Ok((a, who, h))
}

fn reply<T: Serialize>(status: u16, v: &T) -> Response {
    let body = serde_json::to_vec(v).unwrap_or_else(|_| br#"{"title":"The answer couldn't be written","status":500}"#.to_vec());
    let mut r = (StatusCode::from_u16(status).unwrap_or(StatusCode::OK), body).into_response();
    r.headers_mut().insert(header::CONTENT_TYPE, "application/json; charset=utf-8".parse().expect("a header value"));
    r.headers_mut().insert(header::CACHE_CONTROL, "no-store".parse().expect("a header value"));
    r
}

fn parse<T: for<'a> Deserialize<'a> + Default>(body: &Bytes, limit: usize) -> Res<T> {
    if body.len() > limit {
        return Err(Fail::new(400, "That request is too big."));
    }
    if body.iter().all(u8::is_ascii_whitespace) {
        return Ok(T::default());
    }
    serde_json::from_slice(body).map_err(|e| Fail::new(400, e.to_string()))
}

/// What a body of 4 KB may hold.
const SMALL: usize = 4096;

async fn list(cx: Cx) -> Result<Response, Fail> {
    let (a, who, h) = gate(&cx).await?;
    Ok(reply(200, &a.rigs(&who, &h).await))
}

async fn find(cx: Cx) -> Result<Response, Fail> {
    let (a, who, _) = gate(&cx).await?;
    Ok(reply(200, &a.find(&who).await?))
}

#[derive(Deserialize, Default)]
#[serde(rename_all = "camelCase")]
struct AddBody {
    #[serde(default)]
    address: String,
    #[serde(default)]
    name: String,
    #[serde(default)]
    confirm_public: bool,
}

async fn add(cx: Cx, body: Bytes) -> Result<Response, Fail> {
    let (a, who, h) = gate(&cx).await?;
    crate::rigs::admin(&who)?;
    let b: AddBody = parse(&body, SMALL)?;
    Ok(reply(201, &a.add(&who, &h, &b.address, &b.name, b.confirm_public).await?))
}

#[derive(Deserialize, Default)]
#[serde(rename_all = "camelCase")]
struct UpdateBody {
    name: Option<String>,
    address: Option<String>,
    remote_address: Option<String>,
    mac: Option<String>,
    #[serde(default)]
    confirm_public: bool,
}

async fn update(cx: Cx, Path(id): Path<String>, body: Bytes) -> Result<Response, Fail> {
    let (a, who, h) = gate(&cx).await?;
    crate::rigs::admin(&who)?;
    let b: UpdateBody = parse(&body, SMALL)?;
    // A form sends every control, so an empty address or hardware address means "as it is".
    let keep = |v: Option<String>| v.filter(|s| !s.trim().is_empty());
    let u = Update {
        name: b.name,
        address: keep(b.address),
        remote_address: b.remote_address,
        mac: keep(b.mac),
        confirm_public: b.confirm_public,
    };
    Ok(reply(200, &a.update(&who, &h, &id, u).await?))
}

async fn remove(cx: Cx, Path(id): Path<String>) -> Result<Response, Fail> {
    let (a, who, h) = gate(&cx).await?;
    Ok(reply(200, &a.remove(&who, &h, &id).await?))
}

async fn pair(cx: Cx, Path(id): Path<String>) -> Result<Response, Fail> {
    let (a, who, h) = gate(&cx).await?;
    Ok(reply(200, &a.start_pair(&who, &h, &id).await?))
}

async fn pair_status(cx: Cx, Path(id): Path<String>) -> Result<Response, Fail> {
    let (a, who, h) = gate(&cx).await?;
    Ok(reply(200, &a.pair_status(&who, &h, &id).await?))
}

async fn pair_cancel(cx: Cx, Path(id): Path<String>) -> Result<Response, Fail> {
    let (a, who, h) = gate(&cx).await?;
    Ok(reply(200, &a.pair_cancel(&who, &h, &id).await?))
}

async fn device(cx: Cx, Path(id): Path<String>, body: Bytes) -> Result<Response, Fail> {
    let (a, who, h) = gate(&cx).await?;
    crate::rigs::admin(&who)?;
    let b: DevicePin = parse(&body, SMALL).map_err(|_| Fail::new(400, "That request couldn't be read."))?;
    Ok(reply(200, &a.device_pin(&who, &h, &id, &b).await?))
}

async fn sync(cx: Cx, Path(id): Path<String>) -> Result<Response, Fail> {
    let (a, who, h) = gate(&cx).await?;
    crate::rigs::admin(&who)?;
    let rig = a.rig_for(&who, &h, &id).await?;
    Ok(reply(200, &a.sync_rig(&h.module, rig.id).await?))
}

async fn apps(cx: Cx, Path(id): Path<String>) -> Result<Response, Fail> {
    let (a, who, h) = gate(&cx).await?;
    crate::rigs::admin(&who)?;
    let rig = a.rig_for(&who, &h, &id).await?;
    Ok(reply(200, &crate::apps::views_of(&rig)))
}

#[derive(Deserialize, Default)]
struct ShownBody {
    #[serde(default)]
    app: i64,
    #[serde(default)]
    shown: bool,
}

async fn app_shown(cx: Cx, Path(id): Path<String>, body: Bytes) -> Result<Response, Fail> {
    let (a, who, h) = gate(&cx).await?;
    crate::rigs::admin(&who)?;
    let rig = a.rig_for(&who, &h, &id).await?;
    let b: ShownBody = parse(&body, 1024)?;
    Ok(reply(200, &a.show_app(&h, rig.id, b.app, b.shown).await?))
}

async fn wake(cx: Cx, Path(id): Path<String>) -> Result<Response, Fail> {
    let (a, who, h) = gate(&cx).await?;
    Ok(reply(200, &a.wake(&who, &h, &id).await?))
}

async fn quit(cx: Cx, Path(id): Path<String>) -> Result<Response, Fail> {
    let (a, who, h) = gate(&cx).await?;
    Ok(reply(200, &a.quit(&who, &h, &id).await?))
}

async fn play(cx: Cx, Path(item): Path<String>, body: Bytes) -> Result<Response, Fail> {
    let (a, who, h) = gate(&cx).await?;
    let dev: Device = parse(&body, SMALL)?;
    Ok(reply(200, &a.play_plan(&who, &settings_of(&cx).await, &h, &item, dev).await?))
}

async fn start(cx: Cx, Path(item): Path<String>) -> Result<Response, Fail> {
    let (a, who, h) = gate(&cx).await?;
    Ok(reply(200, &a.start_on_pc(&who, &h, &item).await?))
}

async fn stream(cx: Cx, Path(item): Path<String>, body: Bytes) -> Result<Response, Fail> {
    let (a, who, h) = gate(&cx).await?;
    let set = settings_of(&cx).await;
    let q: PlayRequest = parse::<PlayRequest>(&body, MAX_PLAY_BODY)?.or_chosen(set.chosen).for_device(cx.device());
    Ok(reply(200, &a.stream(&who, &set, &h, &item, q).await?))
}

async fn start_progress(cx: Cx) -> Result<Response, Fail> {
    let who = cx.person().map(Who::of).ok_or_else(|| Fail::new(401, "Sign in first."))?;
    Ok(reply(200, &app()?.start_progress(&who)))
}

async fn start_cancel(cx: Cx) -> Result<Response, Fail> {
    let who = cx.person().map(Who::of).ok_or_else(|| Fail::new(401, "Sign in first."))?;
    Ok(reply(200, &app()?.start_cancel(&who).await))
}

async fn session(cx: Cx, Path(sid): Path<String>) -> Result<Response, Fail> {
    let who = cx.person().map(Who::of).ok_or_else(|| Fail::new(401, "Sign in first."))?;
    Ok(reply(200, &app()?.session(&who, &sid)?))
}

#[derive(Deserialize, Default)]
struct OfferBody {
    #[serde(default)]
    sdp: String,
}

async fn webrtc(cx: Cx, Path(sid): Path<String>, body: Bytes) -> Result<Response, Fail> {
    let who = cx.person().map(Who::of).ok_or_else(|| Fail::new(401, "Sign in first."))?;
    let b: OfferBody = parse(&body, (256 << 10) + 1024).map_err(|_| Fail::new(400, "That offer couldn't be read."))?;
    let a = app()?;
    a.stream_for(&who, &sid)?;
    Ok(reply(200, &json!({ "sdp": a.webrtc(&who, &sid, &b.sdp).await? })))
}

#[derive(Deserialize, Default)]
struct QuitQuery {
    #[serde(default)]
    quit: String,
}

async fn end(cx: Cx, Path(sid): Path<String>, Query(q): Query<QuitQuery>) -> Result<Response, Fail> {
    let who = cx.person().map(Who::of).ok_or_else(|| Fail::new(401, "Sign in first."))?;
    Ok(reply(200, &app()?.end(&who, &sid, q.quit == "1").await?))
}

async fn local(cx: Cx) -> Result<Response, Fail> {
    let (a, who, h) = gate(&cx).await?;
    Ok(reply(200, &a.local_state(&who, &h).await?))
}

#[derive(Deserialize, Default)]
struct LocalBody {
    #[serde(default)]
    enabled: bool,
}

async fn local_set(cx: Cx, body: Bytes) -> Result<Response, Fail> {
    let (a, who, h) = gate(&cx).await?;
    crate::rigs::admin(&who)?;
    let b: LocalBody = parse(&body, 1024)?;
    Ok(reply(200, &a.set_local(&who, &h, b.enabled).await?))
}

/// The routes of `api.json`.
pub fn router() -> Router {
    Router::new()
        .route("/rigs", get(list).post(add))
        .route("/rigs/find", get(find))
        .route("/rigs/{id}", patch(update).delete(remove))
        .route("/rigs/{id}/pair", post(pair).get(pair_status).delete(pair_cancel))
        .route("/rigs/{id}/devices", post(device))
        .route("/rigs/{id}/sync", post(sync))
        .route("/rigs/{id}/apps", get(apps).post(app_shown))
        .route("/rigs/{id}/wake", post(wake))
        .route("/rigs/{id}/quit", post(quit))
        .route("/games/{id}/play", post(play))
        .route("/games/{id}/start", post(start))
        .route("/games/{id}/stream", post(stream))
        .route("/start", get(start_progress).delete(start_cancel))
        .route("/sessions/{sid}", get(session).delete(end))
        .route("/sessions/{sid}/webrtc", post(webrtc))
        .route("/local", get(local).put(local_set))
}

/// Gives an SDUI source its rows.
/// The shared feature `games.sharedpcs`: the PC games of whoever the calling module acts for. The person's limits are
/// this module's to hold to, whatever the caller says.
pub async fn shared_games(cx: Cx) -> Result<serde_json::Value, witty::Problem> {
    let Some(who) = cx.person().map(Who::of) else {
        return Err(witty::Problem::new(401, "WR4001", "Sign in first", "Nobody is signed in."));
    };
    let unreachable = || witty::Problem::new(503, "WR5003", "Game PCs can't be read now", "WittyRigs can't reach its data right now.");
    let a = app().map_err(|_| unreachable())?;
    let h = hosts_of(&cx);
    if a.first_use() {
        a.reconcile(&h.module).await;
    }
    let set = settings_of(&cx).await;
    Ok(a.shared_games(&who, &set, &h).await)
}

pub async fn source(cx: Cx, name: &'static str, req: SourceRequest) -> Result<SourceAnswer, witty::Problem> {
    let Some(who) = cx.person().map(Who::of) else { return Ok(SourceAnswer::default()) };
    let a = app().map_err(|f| f.problem())?;
    let h = hosts_of(&cx);
    if a.first_use() {
        a.reconcile(&h.module).await;
    }
    let rows = a.rows(&who, &settings_of(&cx).await, &h, name, &req).await;
    // A source that shows nothing to this person asks for nothing again.
    let refresh = if rows.is_empty() { None } else { a.refresh_sec(name, &req) };
    Ok(SourceAnswer { refresh_sec: refresh, ..sources::page(&req, rows) })
}

/// `user.deleted`: that person's streams end.
pub async fn user_deleted(_cx: Cx, e: Event) -> Result<(), witty::Problem> {
    app().map_err(|f| f.problem())?.account_deleted(&e);
    Ok(())
}

/// `library.removed`: the PC that held that library goes with it.
pub async fn library_removed(_cx: Cx, e: Event) -> Result<(), witty::Problem> {
    app().map_err(|f| f.problem())?.library_removed(e).await;
    Ok(())
}

/// The module is going: every stream and pairing ends. When the person asked for the data to go
/// too, so do the libraries it held, and the folder.
pub async fn uninstall(cx: Cx, u: Uninstall) -> Result<(), witty::Problem> {
    let Some(a) = APP.get().cloned().or_else(|| app().ok()) else { return Ok(()) };
    a.stop_all();
    if u.remove_data {
        a.remove_everything(cx.host_as_module()).await;
    }
    Ok(())
}
