// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors

//! The module against a fake PC (the shared fake Sunshine) and a fake host that keeps libraries,
//! as the real one would: nothing leaves this machine, and nothing is played.

use crate::{
    app::{App, RigState, Tuning},
    apps::desktop_like,
    fail::Fail,
    library::{self, Hosts},
    settings::{Settings, Who},
    sources,
    store::Store,
    sunshine,
    ways::{self, Device, Target},
};
use serde_json::{Value, json};
use std::{
    collections::BTreeMap,
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, Ordering},
    },
    time::Duration,
};
use tokio::sync::mpsc;
use witty::{
    HostClient, Problem, host,
    host::HostApi,
    module::{Event, SourceRequest},
    rt::{self, Caller, Http},
    socket,
};
use wittycouch::{
    play::PlayRequest,
    relay::{HostStream, Launcher},
};
use wittycouch_gamestream::fake::{App as FakeApp, Sunshine};
use wittycouch_host::{Event as StreamEvent, Input, OpusConfig, SendError, StreamConfig};

#[derive(Default)]
struct World {
    libraries: Vec<host::Library>,
    items: Vec<host::Item>,
    images: BTreeMap<String, usize>,
    next: u32,
}

struct Fake(Arc<Mutex<World>>);
impl World {
    fn clone_view(&self) -> World {
        World { libraries: self.libraries.clone(), items: self.items.clone(), images: self.images.clone(), next: self.next }
    }
}

impl Fake {
    fn world(&self) -> std::sync::MutexGuard<'_, World> {
        self.0.lock().unwrap()
    }
}

impl HostApi for Fake {
    type Ctx = String;
    async fn create_library(&self, _: String, b: host::LibraryNew) -> Result<host::Library, Problem> {
        let mut w = self.world();
        w.next += 1;
        let l = host::Library { id: format!("L{}", w.next), name: b.name, kind: b.kind, ..Default::default() };
        w.libraries.push(l.clone());
        Ok(l)
    }
    async fn rename_library(&self, _: String, id: String, b: host::LibraryRename) -> Result<host::Library, Problem> {
        let mut w = self.world();
        let l = w.libraries.iter_mut().find(|l| l.id == id).ok_or_else(|| Problem::not_answered("none"))?;
        l.name = b.name;
        Ok(l.clone())
    }
    async fn delete_library(&self, _: String, id: String) -> Result<(), Problem> {
        let mut w = self.world();
        w.libraries.retain(|l| l.id != id);
        w.items.retain(|i| i.library != id);
        Ok(())
    }
    async fn list_libraries(&self, _: String) -> Result<host::Libraries, Problem> {
        Ok(host::Libraries { libraries: self.world().libraries.clone() })
    }
    async fn put_library_items(&self, _: String, id: String, entries: host::LibraryEntries) -> Result<host::LibraryItemIds, Problem> {
        let mut w = self.world();
        let old: Vec<host::Item> = w.items.iter().filter(|i| i.library == id).cloned().collect();
        w.items.retain(|i| i.library != id);
        let mut ids = Vec::new();
        for e in entries {
            // The same path is the same item.
            let was = old.iter().find(|i| i.fields.get("path").and_then(|p| p.as_str()) == Some(&e.path));
            let item_id = was.map_or_else(
                || {
                    w.next += 1;
                    format!("I{}", w.next)
                },
                |i| i.id.clone(),
            );
            let mut fields = e.fields.clone();
            fields.insert("path".into(), e.path.clone().into());
            w.items.push(host::Item {
                id: item_id.clone(),
                library: id.clone(),
                kind: e.kind,
                title: e.title,
                fields,
                tags: e.tags,
                ..host::Item::default()
            });
            ids.push(host::LibraryItemId { path: e.path, id: item_id });
        }
        Ok(ids)
    }
    async fn put_item_picture(
        &self,
        _: String,
        _h: axum::http::HeaderMap,
        id: String,
        _kind: String,
        _data: Vec<u8>,
    ) -> Result<host::PictureMade, Problem> {
        let mut w = self.world();
        // Picture ids start at 5000, as the real host's fake does.
        let made = format!("{}", 5000 + w.images.values().sum::<usize>());
        *w.images.entry(id.clone()).or_default() += 1;
        if let Some(i) = w.items.iter_mut().find(|i| i.id == id) {
            i.pictures = Some(host::ItemPictures { poster: Some(made.clone()), ..host::ItemPictures::default() });
        }
        Ok(host::PictureMade { id: made })
    }
    async fn delete_item_picture(&self, _: String, id: String, _kind: String) -> Result<(), Problem> {
        let mut w = self.world();
        w.images.remove(&id);
        if let Some(i) = w.items.iter_mut().find(|i| i.id == id) {
            i.pictures = None;
        }
        Ok(())
    }
    async fn list_items(&self, token: String, q: host::ListItemsParams) -> Result<host::ItemPage, Problem> {
        // A person with nothing unlocked sees nothing.
        let w = self.world();
        let items = if token == "kid" {
            Vec::new()
        } else {
            w.items.iter().filter(|i| q.library.as_ref().is_none_or(|l| *l == i.library)).cloned().collect()
        };
        Ok(host::ItemPage { items, next: None })
    }
    async fn get_item(&self, token: String, id: String, _: host::GetItemParams) -> Result<host::Item, Problem> {
        let w = self.world();
        w.items.iter().find(|i| i.id == id && token != "kid").cloned().ok_or_else(|| Problem::not_answered("none"))
    }
}

/// What the fake streams were asked: the relay's own launcher seam (`wittycouch::relay::Launcher`)
/// with a PC's stream standing behind it that needs no PC.
#[derive(Default)]
struct FakeStream {
    configs: Mutex<Vec<StreamConfig>>,
    inputs: Mutex<Vec<Input>>,
}

/// One stream: it says it started, and ends when stopped.
struct Stream {
    shared: Arc<FakeStream>,
    stopped: AtomicBool,
    events: Mutex<Option<mpsc::Sender<StreamEvent>>>,
}

impl HostStream for Stream {
    fn send(&self, input: Input) -> Result<(), SendError> {
        if self.stopped.load(Ordering::SeqCst) {
            return Err(SendError::Closed);
        }
        self.shared.inputs.lock().unwrap().push(input);
        Ok(())
    }
    fn stop(&self) {
        self.stopped.store(true, Ordering::SeqCst);
        self.events.lock().unwrap().take();
    }
}

fn fake_launcher(f: &Arc<FakeStream>) -> Launcher {
    let f = f.clone();
    Arc::new(move |config: StreamConfig| {
        let (tx, rx) = mpsc::channel(256);
        f.configs.lock().unwrap().push(config.clone());
        let _ = tx.try_send(StreamEvent::Started);
        let _ = tx.try_send(StreamEvent::VideoSetup { format: 1, width: config.width, height: config.height, fps: config.fps });
        let _ = tx.try_send(StreamEvent::AudioSetup(OpusConfig {
            sample_rate: 48_000,
            channels: 2,
            streams: 1,
            coupled_streams: 1,
            samples_per_frame: 240,
            mapping: [0, 1, 0, 0, 0, 0, 0, 0],
        }));
        (Arc::new(Stream { shared: f.clone(), stopped: AtomicBool::new(false), events: Mutex::new(Some(tx)) }), rx)
    })
}

struct Rig {
    app: Arc<App>,
    world: Arc<Mutex<World>>,
    stream: Arc<FakeStream>,
    admin: Hosts,
    kid: Hosts,
    _dir: tempfile::TempDir,
}

async fn setup() -> Rig {
    setup_with(Tuning::default()).await
}

/// What a test of streams changes: browsers on this machine, and short waits.
fn streaming() -> Tuning {
    Tuning { loopback_media: true, no_viewer_limit: Duration::from_secs(5), start_limit: Duration::from_secs(3), ..Tuning::default() }
}

async fn setup_with(tuning: Tuning) -> Rig {
    let dir = tempfile::tempdir().unwrap();
    let world = Arc::new(Mutex::new(World::default()));
    let at = socket::address(dir.path(), "host");
    let guard = |_: &'static _, p: &axum::http::request::Parts| {
        Ok(p.headers["authorization"].to_str().unwrap().trim_start_matches("Bearer ").to_owned())
    };
    tokio::spawn(axum::serve(socket::Listener::bind(&at).unwrap(), host::router(Arc::new(Fake(world.clone())), guard)).into_future());
    let mk = |t: &str| Hosts {
        module: HostClient(Caller::new(Http::new(&at), rt::bearer("module").unwrap())),
        me: HostClient(Caller::new(Http::new(&at), rt::bearer(t).unwrap())),
    };
    let data = dir.path().join("data");
    std::fs::create_dir_all(&data).unwrap();
    let stream = Arc::new(FakeStream::default());
    let app = App::new(data.clone(), Store::open(&data).unwrap(), fake_launcher(&stream), tuning);
    Rig { app, world, stream, admin: mk("admin"), kid: mk("kid"), _dir: dir }
}

static ADMIN: std::sync::LazyLock<Who> = std::sync::LazyLock::new(|| Who { id: "1".into(), admin: true, limits: Vec::new() });
fn person() -> Who {
    Who { id: "2".into(), admin: false, limits: Vec::new() }
}

async fn pc() -> Sunshine {
    let pc = Sunshine::start().await.unwrap();
    {
        let mut s = pc.settings();
        s.name = "Den PC".into();
        s.apps = vec![FakeApp::new(1, "Space Game"), FakeApp::new(2, "Desktop"), FakeApp::new(3, "Farm Game")];
    }
    pc
}

async fn paired(r: &Rig, pc: &Sunshine) -> crate::rigs::RigView {
    let v = r.app.add(&ADMIN, &r.admin, &format!("127.0.0.1:{}", pc.port()), "", true).await.unwrap();
    let p = r.app.start_pair(&ADMIN, &r.admin, &v.id.to_string()).await.unwrap();
    assert!(pc.wait_for_pairing(Duration::from_secs(10)).await);
    assert!(pc.type_pin(&p.pin));
    for _ in 0..100 {
        let held =
            r.world.lock().unwrap().items.iter().any(|i| i.fields.get("wittyrigs.rig").and_then(serde_json::Value::as_i64) == Some(v.id));
        if r.app.pairing_of(v.id).state == "paired" && held {
            break;
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    r.app.view_of(&ADMIN, &r.app.store.get(v.id).unwrap()).await
}

#[tokio::test(flavor = "multi_thread")]
async fn a_rig_from_adding_to_a_library_of_games() {
    let r = setup().await;
    let pc = pc().await;
    let v = paired(&r, &pc).await;
    assert_eq!(v.name, "Den PC", "the PC's own name when none was given");
    assert!(v.paired);
    let w = r.world.lock().unwrap().clone_view();
    assert_eq!(w.libraries.len(), 1);
    assert_eq!(w.libraries[0].kind, "rig");
    // The desktop-like app stays out until an administrator says otherwise.
    let mut titles: Vec<_> = w.items.iter().map(|i| i.title.clone()).collect();
    titles.sort();
    assert_eq!(titles, ["Farm Game", "Space Game"]);
    assert!(w.items.iter().all(|i| i.tags == ["Plays on Den PC"] && i.fields["wittyrigs.rig"] == v.id));
    assert!(w.items.iter().all(|i| i.fields["path"].as_str().unwrap().starts_with("rig://")));
    drop(w);
    // The administrator sees where it is; the person doesn't, and a person with nothing unlocked doesn't see it at all.
    assert!(r.app.view_of(&ADMIN, &r.app.store.get(v.id).unwrap()).await.address.is_some());
    let as_person = r.app.rigs(&person(), &r.admin).await;
    assert_eq!(as_person.len(), 1);
    assert!(as_person[0].address.is_none() && as_person[0].web_url.is_none() && as_person[0].fingerprint.is_none());
    assert!(r.app.rigs(&person(), &r.kid).await.is_empty());
    assert!(r.app.rig_for(&person(), &r.kid, &v.id.to_string()).await.is_err());
}

#[tokio::test(flavor = "multi_thread")]
async fn showing_an_app_adds_its_game_and_removing_the_rig_removes_the_library() {
    let r = setup().await;
    let pc = pc().await;
    let v = paired(&r, &pc).await;
    r.app.show_app(&r.admin, v.id, 2, true).await.unwrap();
    assert_eq!(r.world.lock().unwrap().items.len(), 3);
    r.app.show_app(&r.admin, v.id, 3, false).await.unwrap();
    assert_eq!(r.world.lock().unwrap().items.len(), 2);
    // A rename renames the library and every tag.
    let u = crate::rigs::Update { name: Some("Attic".into()), ..Default::default() };
    r.app.update(&ADMIN, &r.admin, &v.id.to_string(), u).await.unwrap();
    {
        let w = r.world.lock().unwrap();
        assert_eq!(w.libraries[0].name, "Attic");
        assert!(w.items.iter().all(|i| i.tags == ["Plays on Attic"]));
    }
    assert!(r.app.remove(&person(), &r.admin, &v.id.to_string()).await.is_err(), "only an administrator removes");
    r.app.remove(&ADMIN, &r.admin, &v.id.to_string()).await.unwrap();
    let w = r.world.lock().unwrap();
    assert!(w.libraries.is_empty() && w.items.is_empty());
    assert!(r.app.store.rigs().is_empty());
}

#[tokio::test(flavor = "multi_thread")]
async fn a_library_deleted_on_the_server_takes_its_rig_and_art_is_kept_when_the_pc_cant_say() {
    let r = setup().await;
    let pc = pc().await;
    let v = paired(&r, &pc).await;
    let lib = r.app.store.get(v.id).unwrap().library;
    // The PC goes quiet: its games stay.
    drop(pc);
    assert!(r.app.sync_rig(&r.admin.module, v.id).await.is_err());
    assert_eq!(r.world.lock().unwrap().items.len(), 2);
    r.world.lock().unwrap().libraries.clear();
    r.app.library_gone(&lib).await;
    assert!(r.app.store.rigs().is_empty());
    // And one removed while this wasn't running is noticed at the next first use.
    let pc2 = pc_again().await;
    let v2 = paired(&r, &pc2).await;
    r.world.lock().unwrap().libraries.push(host::Library { id: "other".into(), ..Default::default() });
    r.world.lock().unwrap().libraries.retain(|l| l.id != r.app.store.get(v2.id).unwrap().library);
    r.app.reconcile(&r.admin.module).await;
    assert!(r.app.store.rigs().is_empty());
}

/// Another PC, which has to have an identity of its own to be added next to the first.
async fn second_pc() -> Sunshine {
    let pc = pc().await;
    {
        let mut s = pc.settings();
        s.name = "Attic PC".into();
        s.uuid = "66666666-7777-8888-9999-000000000000".into();
    }
    pc
}

async fn pc_again() -> Sunshine {
    pc().await
}

#[tokio::test(flavor = "multi_thread")]
async fn addresses_are_checked_and_secrets_stay_home() {
    let r = setup().await;
    let pc = pc().await;
    for bad in ["", "not a host!", "169.254.169.254", "http://x/y"] {
        assert!(r.app.add(&ADMIN, &r.admin, bad, "", false).await.is_err(), "{bad}");
    }
    assert_eq!(r.app.add(&person(), &r.admin, "127.0.0.1", "", false).await.unwrap_err().status, 403);
    let v = paired(&r, &pc).await;
    let json = serde_json::to_string(&r.app.rigs(&person(), &r.admin).await).unwrap();
    assert!(!json.contains("127.0.0.1") && !json.contains("address"), "{json}");
    assert_eq!(r.app.add(&ADMIN, &r.admin, &format!("127.0.0.1:{}", pc.port()), "", true).await.unwrap_err().status, 409, "added twice");
    // The PIN for another device needs a pairing first, and its password is never in an answer.
    let b = crate::rigs::DevicePin { pin: "1234".into(), device: "Phone".into(), username: "u".into(), password: "secret-pass".into() };
    let e = r.app.device_pin(&ADMIN, &r.admin, &v.id.to_string(), &b).await.unwrap_err();
    assert!(!e.message.contains("secret-pass"));
}

#[tokio::test(flavor = "multi_thread")]
async fn the_ways_to_play_follow_the_device_and_never_leak_an_address_to_a_person_away() {
    let r = setup().await;
    let pc = pc().await;
    let v = paired(&r, &pc).await;
    let item = r.world.lock().unwrap().items.iter().find(|i| i.title == "Space Game").unwrap().id.clone();
    let plan =
        r.app.play_plan(&person(), &granted(), &r.admin, &item, Device { client: "browser".into(), os: "windows".into() }).await.unwrap();
    assert!(plan.ready && plan.may_join);
    assert_eq!(plan.methods[0].kind, "client");
    assert!(plan.methods.iter().any(|m| m.kind == "steps"));
    // Away from home with no address set: nothing a client app could use.
    let away =
        r.app.play_plan(&person(), &from_away(), &r.admin, &item, Device { client: "desktop".into(), os: "mac".into() }).await.unwrap();
    assert!(away.methods.iter().all(|m| m.args.is_empty() && m.text.is_empty()));
    assert!(!away.message.contains("127.0.0.1"));
    // Someone who may not see the game gets nothing.
    assert!(r.app.play_plan(&person(), &granted(), &r.kid, &item, Device::default()).await.is_err());
    // Starting it on the PC records who started it, who may then end it.
    r.app.start_on_pc(&person(), &r.admin, &item).await.unwrap();
    assert_eq!(pc.running(), 1);
    let other = Who { id: "3".into(), admin: false, limits: Vec::new() };
    assert_eq!(r.app.quit(&other, &r.admin, &v.id.to_string()).await.unwrap_err().status, 403);
    r.app.quit(&person(), &r.admin, &v.id.to_string()).await.unwrap();
    assert_eq!(pc.running(), 0);
}

#[test]
fn desktop_like_apps_are_told_by_whole_words() {
    for t in ["Desktop", "Steam Big Picture desktop", "Windows Terminal", "Command Prompt", "PowerShell"] {
        assert!(desktop_like(t), "{t}");
    }
    for t in ["Desktopia Adventures", "Space Game", "Terminalator"] {
        assert!(!desktop_like(t), "{t}");
    }
}

#[test]
fn sunshine_is_found_where_its_installers_put_it() {
    let none = |_: &str| String::new();
    let nopath = |_: &str| None;
    for (os, want) in
        [("windows", r"C:\Program Files\Sunshine\sunshine.exe"), ("linux", "/usr/bin/sunshine"), ("macos", "/opt/homebrew/bin/sunshine")]
    {
        assert_eq!(sunshine::find_with(os, &none, &|p| p == want, &nopath), want);
    }
    let env = |k: &str| if k == "SystemRoot" { r"D:\Windows".to_owned() } else { String::new() };
    let want = r"D:\Program Files\Sunshine\sunshine.exe";
    assert_eq!(sunshine::find_with("windows", &env, &|p| p == want, &nopath), want);
    let home = |k: &str| if k == "HOME" { "/home/g".to_owned() } else { String::new() };
    let fp = "/home/g/.local/share/flatpak/exports/bin/dev.lizardbyte.app.Sunshine";
    assert_eq!(sunshine::find_with("linux", &home, &|p| p == fp, &nopath), fp);
    assert_eq!(sunshine::find_with("linux", &none, &|_| false, &|_| Some("/x/sunshine".into())), "/x/sunshine");
    assert_eq!(sunshine::find_with("linux", &none, &|_| false, &nopath), "");
}

#[test]
fn a_command_to_paste_is_quoted_for_its_shell_and_odd_names_get_none() {
    let t = Target { rig_name: "PC".into(), address: "10.0.0.2".into(), app_id: 1, app_name: "It's a game".into(), ..Target::default() };
    let args = ways::moonlight_args(&t).unwrap();
    assert_eq!(ways::command_line("linux", &args), "moonlight 'stream' '10.0.0.2' 'It'\\''s a game'");
    assert!(ways::command_line("windows", &args).contains("'It''s a game'"));
    let bad = Target { app_name: "--evil".into(), ..t.clone() };
    assert!(ways::moonlight_args(&bad).is_none());
    let multi = Target { app_name: "a\nb".into(), ..t };
    assert!(ways::moonlight_args(&multi).is_none());
    assert_eq!(ways::with_port("::1", 48000), "[::1]:48000");
}

#[test]
fn settings_are_kept_to_their_ranges() {
    let v = |k: &str, x: serde_json::Value| -> BTreeMap<String, serde_json::Value> { [(k.to_owned(), x)].into() };
    assert_eq!(Settings::from_values(&Default::default()).max_streams, 2);
    assert_eq!(Settings::from_values(&v("maxStreams", 99.into())).max_streams, 16);
    assert_eq!(Settings::from_values(&v("maxStreams", 5.into())).max_streams, 5);
    assert_eq!(Settings::from_values(&v("udpPort", 40000.into())).media_port, None, "the port is granted, not a setting");
}

#[test]
fn screens_run_commands_the_module_answers() {
    let read = |f: &str| -> serde_json::Value {
        serde_json::from_str(&std::fs::read_to_string(format!("{}/../../{f}", env!("CARGO_MANIFEST_DIR"))).unwrap()).unwrap()
    };
    let screens = read("screens.json");
    // Every command is a uiCommand: no `call`, no route, and a handler registered under its name.
    for c in screens["commands"].as_array().unwrap() {
        assert!(c.get("call").is_none() && c.get("path").is_none() && c.get("method").is_none(), "{}", c["op"]);
        let name = c["op"].as_str().unwrap().strip_prefix("wittyrigs:").expect("the module's prefix");
        assert!(crate::commands::NAMES.contains(&name), "{name}");
    }
    assert_eq!(screens["commands"].as_array().unwrap().len(), crate::commands::NAMES.len());
    let pages: Vec<&str> = screens["pages"].as_array().unwrap().iter().map(|p| p["id"].as_str().unwrap()).collect();
    for id in [crate::sources::PAGE_RIG, crate::sources::PAGE_PLAY] {
        assert!(pages.contains(&id), "{id}");
    }
    let _ = library::KIND;
}

// ------------------------------------------------------------------ helpers for what follows

fn code<T>(r: Result<T, Fail>) -> u16 {
    r.err().expect("it should have been refused").status
}

/// A source's parameters.
fn asked(params: &[(&str, Value)]) -> SourceRequest {
    SourceRequest { params: params.iter().map(|(k, v)| ((*k).to_owned(), v.clone())).collect(), ..SourceRequest::default() }
}

type Row = BTreeMap<String, Value>;

fn by_id<'a>(rows: &'a [Row], id: &str) -> &'a Row {
    rows.iter().find(|r| r["id"] == id).unwrap_or_else(|| panic!("no row {id} in {rows:?}"))
}

/// The item of a game of one PC, by title.
fn game_of(r: &Rig, rig: i64, title: &str) -> String {
    let w = r.world.lock().unwrap();
    w.items.iter().find(|i| i.title == title && i.fields["wittyrigs.rig"] == rig).unwrap_or_else(|| panic!("no {title}")).id.clone()
}

/// Says how a PC is, as the status the module last read would.
fn seed(r: &Rig, rig: i64, state: &str, game: Option<&str>) {
    let s = RigState {
        state: state.into(),
        message: "It is as it is.".into(),
        current_game: game.map(Into::into),
        current_app: 0,
        version: String::new(),
    };
    r.app.st().statuses.insert(rig, (std::time::Instant::now(), s));
}

async fn until(what: &str, f: impl Fn() -> bool) {
    for _ in 0..300 {
        if f() {
            return;
        }
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    panic!("never: {what}");
}

fn event(kind: &str, data: Value) -> Event {
    Event { r#type: kind.into(), data, ..Event::default() }
}

// ------------------------------------------------------------------ streams (RIG-020 to 024)

#[tokio::test(flavor = "multi_thread")]
async fn a_stream_starts_as_asked_and_is_its_persons_own_to_see_and_end() {
    let r = setup_with(streaming()).await;
    let pc = pc().await;
    let v = paired(&r, &pc).await;
    let set = granted();
    let space = game_of(&r, v.id, "Space Game");
    // The sizes asked for are kept to their ranges, and the PC is told what is left.
    let q = PlayRequest { width: 99999, height: 1, fps: 100_000, bitrate: 1 };
    let st = r.app.stream(&person(), &set, &r.admin, &space, q).await.unwrap();
    assert_eq!(st.title, "Space Game");
    assert_eq!(pc.running(), 1);
    assert!(pc.last_launch().contains("mode=3840x360x120"), "sent {}", pc.last_launch());
    let cfg = r.stream.configs.lock().unwrap()[0].clone();
    assert_eq!((cfg.width, cfg.height, cfg.fps, cfg.bitrate_kbps), (3840, 360, 120, 1000));
    assert_eq!(cfg.packet_size, 1392, "a PC at home gets the usual packets");
    assert!(cfg.ri_key != [0; 16] && cfg.ri_iv != [0; 16], "the input key was never made");
    assert!(r.app.busy());
    // The size and rate are what the PC said it sends.
    until("the picture's size", || r.app.session(&person(), &st.id).is_ok_and(|s| s.width == 3840 && s.fps == 120)).await;
    // Nobody else reaches it.
    let other = Who { id: "3".into(), admin: false, limits: Vec::new() };
    for res in [
        r.app.session(&other, &st.id).map(drop),
        r.app.webrtc(&other, &st.id, "x").await.map(drop),
        r.app.end(&other, &st.id, false).await.map(drop),
    ] {
        assert_eq!(code(res), 404, "by another account");
    }
    // A player asks first: another person may not join what this one plays.
    r.app.forget_status(v.id);
    assert!(!r.app.play_plan(&other, &set, &r.admin, &space, Device::default()).await.unwrap().may_join);
    // A bad offer, and one that is too big.
    assert_eq!(code(r.app.webrtc(&person(), &st.id, "not an offer").await), 502);
    assert_eq!(code(r.app.webrtc(&person(), &st.id, &"x".repeat(300 << 10)).await), 400);
    // Playing again replaces the last stream, and another game can't start while one runs.
    let second = r.app.stream(&person(), &set, &r.admin, &space, PlayRequest::default()).await.unwrap();
    assert_ne!(second.id, st.id);
    until("the first stream to go", || r.app.session(&person(), &st.id).is_err()).await;
    let farm = game_of(&r, v.id, "Farm Game");
    assert_eq!(code(r.app.stream(&person(), &set, &r.admin, &farm, PlayRequest::default()).await.map(drop)), 409);
    // Ending a stream leaves the game running on the PC; asking to quit ends that too.
    r.app.end(&person(), &second.id, false).await.unwrap();
    assert_eq!(pc.running(), 1, "the game keeps running");
    until("the stream to go", || r.app.session(&person(), &second.id).is_err()).await;
    let third = r.app.stream(&person(), &set, &r.admin, &space, PlayRequest::default()).await.unwrap();
    assert_eq!(r.app.end(&person(), &third.id, true).await.unwrap()["ok"], true);
    assert_eq!(pc.running(), 0, "the game was ended on the PC");
    until("nothing to be busy with", || !r.app.busy()).await;
}

/// Streaming, with a PC that was woken for a game asked every 40 ms for up to `limit`.
fn waking(limit: Duration) -> Tuning {
    Tuning { wake_wait: wittycouch::starts::Wait { every: Duration::from_millis(40), limit }, ..streaming() }
}

/// Waits (a little at a time) until what a person's start is waiting for is `phase`.
async fn start_is(r: &Rig, who: &Who, phase: &str) {
    for _ in 0..400 {
        if r.app.start_progress(who)["phase"] == phase {
            return;
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    panic!("never {phase}: {}", r.app.start_progress(who));
}

#[tokio::test(flavor = "multi_thread")]
async fn playing_on_a_sleeping_pc_wakes_it_waits_and_starts() {
    let r = setup_with(waking(Duration::from_secs(20))).await;
    let pc = pc().await;
    let v = paired(&r, &pc).await;
    r.app.store.edit(v.id, |x| x.mac = "aa:bb:cc:dd:ee:02".into()).unwrap();
    let space = game_of(&r, v.id, "Space Game");
    assert_eq!(r.app.start_progress(&person())["phase"], Value::Null, "nothing is on its way");
    pc.settings().asleep = true;
    let (app, admin, item) = (r.app.clone(), r.admin.clone(), space.clone());
    let playing = tokio::spawn(async move { app.stream(&person(), &granted(), &admin, &item, PlayRequest::default()).await });
    start_is(&r, &person(), "waking").await;
    assert_eq!(r.app.start_progress(&ADMIN)["phase"], Value::Null, "it is this person's alone");
    assert!(!playing.is_finished(), "it gave up on a sleeping PC");
    assert_eq!(pc.running(), 0, "nothing was started on a PC that was asleep");
    pc.settings().asleep = false;
    let st = playing.await.unwrap().expect("it started once the PC answered");
    assert_eq!((st.title.as_str(), pc.running()), ("Space Game", 1));
    assert_eq!(r.app.start_progress(&person())["phase"], Value::Null, "nothing is on its way any more");
    assert!(r.app.session(&person(), &st.id).is_ok());
}

#[tokio::test(flavor = "multi_thread")]
async fn a_pc_that_does_not_wake_in_time_is_given_up_on_with_a_message() {
    let r = setup_with(waking(Duration::from_millis(300))).await;
    let pc = pc().await;
    let v = paired(&r, &pc).await;
    r.app.store.edit(v.id, |x| x.mac = "aa:bb:cc:dd:ee:02".into()).unwrap();
    let (set, space) = (granted(), game_of(&r, v.id, "Space Game"));
    pc.settings().asleep = true;
    let e = r.app.stream(&person(), &set, &r.admin, &space, PlayRequest::default()).await.expect_err("the PC never woke");
    assert_eq!((e.status, e.flag), (502, Some("wakeTimedOut")));
    assert!(e.message.contains("didn't wake up in time"), "{}", e.message);
    assert_eq!(r.app.start_progress(&person())["phase"], Value::Null);
    assert!(!r.app.busy(), "a start that gave up is still counted");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_start_that_is_waiting_for_a_pc_can_be_given_up() {
    let r = setup_with(waking(Duration::from_secs(60))).await;
    let pc = pc().await;
    let v = paired(&r, &pc).await;
    r.app.store.edit(v.id, |x| x.mac = "aa:bb:cc:dd:ee:02".into()).unwrap();
    let space = game_of(&r, v.id, "Space Game");
    pc.settings().asleep = true;
    let (app, admin, item) = (r.app.clone(), r.admin.clone(), space.clone());
    let playing = tokio::spawn(async move { app.stream(&person(), &granted(), &admin, &item, PlayRequest::default()).await });
    start_is(&r, &person(), "waking").await;
    assert_eq!(r.app.start_cancel(&ADMIN).await["cancelled"], false, "someone else's");
    assert_eq!(r.app.start_cancel(&person()).await["cancelled"], true);
    let e = playing.await.unwrap().expect_err("it was given up");
    assert_eq!((e.status, e.flag), (409, Some("cancelled")));
    assert_eq!(r.app.start_cancel(&person()).await["cancelled"], false, "nothing is left to give up");
    // And at once, a start can follow.
    pc.settings().asleep = false;
    assert!(r.app.stream(&person(), &granted(), &r.admin, &space, PlayRequest::default()).await.is_ok());
}

#[tokio::test(flavor = "multi_thread")]
async fn a_pc_that_cannot_be_woken_says_so_at_once() {
    let r = setup_with(waking(Duration::from_secs(60))).await;
    let pc = pc().await;
    let v = paired(&r, &pc).await;
    r.app.store.edit(v.id, |x| x.mac.clear()).unwrap();
    let space = game_of(&r, v.id, "Space Game");
    pc.settings().asleep = true;
    let e = r.app.stream(&person(), &granted(), &r.admin, &space, PlayRequest::default()).await.expect_err("asleep");
    assert_eq!((e.status, e.flag), (502, None));
    assert!(e.message.contains("asleep"), "{}", e.message);
}

#[tokio::test(flavor = "multi_thread")]
async fn streams_are_kept_to_the_limit_and_to_a_pc_that_trusts_this_server() {
    let r = setup_with(streaming()).await;
    let (pc1, pc2) = (pc().await, second_pc().await);
    let a = paired(&r, &pc1).await;
    let b = paired(&r, &pc2).await;
    let set = Settings { max_streams: 1, ..granted() };
    let on_a = game_of(&r, a.id, "Space Game");
    let on_b = game_of(&r, b.id, "Space Game");
    r.app.stream(&person(), &set, &r.admin, &on_a, PlayRequest::default()).await.unwrap();
    let other = Who { id: "3".into(), admin: false, limits: Vec::new() };
    assert_eq!(code(r.app.stream(&other, &set, &r.admin, &on_b, PlayRequest::default()).await.map(drop)), 503, "past the limit");
    // The same person replaces their own, so the limit is not theirs to hit.
    r.app.stream(&person(), &set, &r.admin, &on_a, PlayRequest::default()).await.unwrap();
    assert_eq!(r.app.st().sessions.len(), 1);
    // A PC that has forgotten this server is not streamed from, and the page is told to pair again.
    pc2.forget();
    r.app.forget_status(b.id);
    let big = Settings { max_streams: 4, ..granted() };
    let e = r.app.stream(&other, &big, &r.admin, &on_b, PlayRequest::default()).await.expect_err("refused");
    assert_eq!((e.status, e.flag), (409, Some("needPair")));
    // And anyone who may not see the game gets nothing.
    assert!(r.app.stream(&person(), &set, &r.kid, &on_a, PlayRequest::default()).await.is_err());
}

#[test]
fn only_a_pc_on_the_internet_is_remote() {
    use crate::streams::is_remote;
    assert!(is_remote("8.8.8.8"));
    assert!(!is_remote("192.168.1.2") && !is_remote("fd00::1") && !is_remote("127.0.0.1") && !is_remote("not an address"));
}

#[tokio::test(flavor = "multi_thread")]
async fn an_account_that_is_deleted_loses_its_streams_and_only_its_own() {
    let r = setup_with(streaming()).await;
    let (pc1, pc2) = (pc().await, second_pc().await);
    let a = paired(&r, &pc1).await;
    let b = paired(&r, &pc2).await;
    let set = granted();
    let mine = r.app.stream(&person(), &set, &r.admin, &game_of(&r, a.id, "Space Game"), PlayRequest::default()).await.unwrap();
    let other = Who { id: "3".into(), admin: false, limits: Vec::new() };
    let theirs = r.app.stream(&other, &set, &r.admin, &game_of(&r, b.id, "Space Game"), PlayRequest::default()).await.unwrap();
    // An event that names no account, or nobody, ends nothing.
    for data in [json!({}), json!({ "user": "" }), json!({ "user": 2 }), json!(null)] {
        r.app.account_deleted(&event("user.deleted", data));
    }
    assert!(r.app.session(&person(), &mine.id).is_ok() && r.app.session(&other, &theirs.id).is_ok());
    // The host's own event, for account 2.
    r.app.account_deleted(&event("user.deleted", json!({ "user": "2" })));
    until("the stream to end", || r.app.session(&person(), &mine.id).is_err()).await;
    assert!(r.app.session(&other, &theirs.id).is_ok(), "someone else's stream went");
}

#[tokio::test(flavor = "multi_thread")]
async fn the_hosts_events_are_acted_on() {
    let r = setup().await;
    let pc = pc().await;
    let v = paired(&r, &pc).await;
    let lib = r.app.store.get(v.id).unwrap().library;
    // A library that isn't a PC's, or an event that names none, changes nothing.
    r.app.library_removed(event("library.removed", json!({ "library": "elsewhere", "kind": "rig" }))).await;
    r.app.library_removed(event("library.removed", json!({ "library": "", "kind": "rig" }))).await;
    r.app.library_removed(event("library.removed", json!(7))).await;
    assert_eq!(r.app.store.rigs().len(), 1);
    // The PC that held the library goes with it.
    r.app.library_removed(event("library.removed", json!({ "library": lib, "kind": "rig" }))).await;
    assert!(r.app.store.rigs().is_empty());
    // A library gone while the module wasn't running is found at first use, once.
    let pc2 = pc_again().await;
    let v2 = paired(&r, &pc2).await;
    r.world.lock().unwrap().libraries.retain(|l| l.id != r.app.store.get(v2.id).unwrap().library);
    r.world.lock().unwrap().libraries.push(host::Library { id: "other".into(), ..Default::default() });
    r.app.reconcile(&r.admin.module).await;
    assert!(r.app.store.rigs().is_empty());
    // An empty answer from the host could be anything, so it takes nothing away.
    let pc3 = pc_again().await;
    paired(&r, &pc3).await;
    r.world.lock().unwrap().libraries.clear();
    r.app.reconcile(&r.admin.module).await;
    assert_eq!(r.app.store.rigs().len(), 1);
}

#[tokio::test(flavor = "multi_thread")]
async fn uninstalling_takes_the_data_and_the_libraries_only_when_asked() {
    let r = setup_with(streaming()).await;
    let (pc1, pc2) = (pc().await, second_pc().await);
    let a = paired(&r, &pc1).await;
    paired(&r, &pc2).await;
    r.app.identity().await.unwrap();
    let stream = r.app.stream(&person(), &granted(), &r.admin, &game_of(&r, a.id, "Space Game"), PlayRequest::default()).await.unwrap();
    let data = r.app.dir.clone();
    assert!(data.join("identity").exists() && data.join(crate::store::FILE).exists());
    // Keeping the data: only what is running stops.
    r.app.stop_all();
    until("the stream to end", || r.app.session(&person(), &stream.id).is_err()).await;
    assert_eq!(r.app.store.rigs().len(), 2);
    assert_eq!(r.world.lock().unwrap().libraries.len(), 2);
    assert!(data.join("identity").exists() && data.join(crate::store::FILE).exists());
    // Asked to remove the data: each PC's library goes, and the key and the list.
    r.app.remove_everything(&r.admin.module).await;
    let w = r.world.lock().unwrap();
    assert!(w.libraries.is_empty() && w.items.is_empty());
    drop(w);
    assert!(r.app.store.rigs().is_empty());
    assert!(!data.join("identity").exists() && !data.join(crate::store::FILE).exists());
}

#[tokio::test(flavor = "multi_thread")]
async fn a_moonlight_apps_pin_reaches_the_pc_and_sunshines_password_is_not_kept() {
    let r = setup().await;
    let pc = pc().await;
    let v = paired(&r, &pc).await;
    let b = crate::rigs::DevicePin { pin: "4321".into(), device: "Phone".into(), username: "admin".into(), password: "secret".into() };
    pc.pending_device("Phone");
    assert_eq!(code(r.app.device_pin(&person(), &r.admin, &v.id.to_string(), &b).await), 403);
    r.app.device_pin(&ADMIN, &r.admin, &v.id.to_string(), &b).await.unwrap();
    let kept = std::fs::read_to_string(r._dir.path().join("data").join("wittyrigs.json")).unwrap();
    assert!(!kept.contains("\"secret\""), "{kept}");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_games_own_picture_is_put_once_and_a_shared_one_not_at_all() {
    let r = setup().await;
    let pc = pc().await;
    pc.settings().apps[0].image = Some(b"\x89PNG\r\n\x1a\nits own".to_vec());
    let v = paired(&r, &pc).await;
    let own = game_of(&r, v.id, "Space Game");
    let shared = game_of(&r, v.id, "Farm Game");
    r.app.sync_rig(&r.admin.module, v.id).await.unwrap();
    let w = r.world.lock().unwrap();
    assert_eq!(w.images.get(&own), Some(&1), "put once, and not again while it is the same");
    assert_eq!(w.images.get(&shared), None, "the PC's default picture is no picture");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_pcs_card_is_asked_for_again_and_sooner_after_a_wake() {
    let r = setup().await;
    let pc = pc().await;
    let v = paired(&r, &pc).await;
    let req = SourceRequest { params: [("rig".to_owned(), json!(v.id))].into(), ..Default::default() };
    assert_eq!(r.app.refresh_sec(sources::RIG, &req), Some(15));
    assert_eq!(r.app.refresh_sec(sources::RIGS, &SourceRequest::default()), Some(15));
    assert_eq!(r.app.refresh_sec(sources::PLAY, &req), None);
    r.app.st().last_wake.insert(v.id, std::time::Instant::now());
    assert_eq!(r.app.refresh_sec(sources::RIG, &req), Some(4));
}

// ------------------------------------------------------------------ away from home (RIG-067)

#[tokio::test(flavor = "multi_thread")]
async fn away_from_home_a_person_is_given_only_the_address_set_for_that() {
    let r = setup().await;
    let pc = pc().await;
    let v = paired(&r, &pc).await;
    let item = game_of(&r, v.id, "Space Game");
    let away = |os: &str| Device { client: "desktop".into(), os: os.into() };
    let plan = r.app.play_plan(&person(), &from_away(), &r.admin, &item, away("mac")).await.unwrap();
    assert!(plan.methods.iter().all(|m| m.args.is_empty() && m.text.is_empty()), "no address, so nothing to use");
    assert!(plan.message.contains("private network"), "{}", plan.message);
    // An administrator sets one; only an administrator can.
    let set = |a: &str| crate::rigs::Update { remote_address: Some(a.into()), ..Default::default() };
    assert_eq!(code(r.app.update(&person(), &r.admin, &v.id.to_string(), set("10.8.0.2")).await), 403);
    let updated = r.app.update(&ADMIN, &r.admin, &v.id.to_string(), set("10.8.0.2")).await.unwrap();
    assert_eq!(updated.remote_address.as_deref(), Some("10.8.0.2"));
    assert!(r.app.rigs(&person(), &r.admin).await[0].remote_address.is_none(), "a person is not told where it is");
    let plan = r.app.play_plan(&person(), &from_away(), &r.admin, &item, away("mac")).await.unwrap();
    let said = serde_json::to_string(&plan.methods).unwrap();
    assert!(said.contains("10.8.0.2"), "{said}");
    assert!(!plan.message.contains("private network") && !said.contains("127.0.0.1"));
    // At home that address is not used (this PC is at the loopback, which means nothing to a person).
    let home = r.app.play_plan(&person(), &granted(), &r.admin, &item, away("mac")).await.unwrap();
    assert!(!serde_json::to_string(&home.methods).unwrap().contains("10.8.0.2"));
    // And a blank clears it.
    let cleared = r.app.update(&ADMIN, &r.admin, &v.id.to_string(), set("")).await.unwrap();
    assert!(cleared.remote_address.is_none());
    assert_eq!(code(r.app.update(&ADMIN, &r.admin, &v.id.to_string(), set("not an address!")).await), 400);
}

// ------------------------------------------------------------------ the sources (RIG-028 to 032, 052 to 056)

#[tokio::test(flavor = "multi_thread")]
async fn the_list_of_pcs_says_how_each_is_and_who_may_see_it() {
    let r = setup().await;
    let pc = pc().await;
    let v = paired(&r, &pc).await;
    let lib = r.app.store.get(v.id).unwrap().library;
    let none = SourceRequest::default();
    let rows = r.app.rows(&ADMIN, &granted(), &r.admin, sources::RIGS, &none).await;
    assert_eq!(rows.len(), 1);
    assert_eq!((&rows[0]["trailing"], &rows[0]["kind"]), (&json!("Ready"), &json!("view")));
    assert_eq!(rows[0]["route"], format!("/library/{lib}"));
    // The labels for each state.
    for (state, label) in
        [("busy", "Playing"), ("asleep", "Asleep"), ("no-sunshine", "Host off"), ("not-paired", "Not paired"), ("error", "Needs a look")]
    {
        seed(&r, v.id, state, (state == "busy").then_some("Space Game"));
        let rows = r.app.rows(&ADMIN, &granted(), &r.admin, sources::RIGS, &none).await;
        assert_eq!(rows[0]["trailing"], label, "{state}");
    }
    assert_eq!(rows_subtitle(&r, v.id, "busy", Some("Space Game")).await, "Space Game is running.");
    // Someone who may see none of its games, or may not use games, sees nothing of it.
    assert!(r.app.rows(&person(), &granted(), &r.kid, sources::RIGS, &none).await.is_empty());
    let barred = Who { id: "2".into(), admin: false, limits: vec!["games".into()] };
    assert!(r.app.rows(&barred, &granted(), &r.admin, sources::RIGS, &none).await.is_empty());
    assert_eq!(r.app.rows(&person(), &granted(), &r.admin, sources::RIGS, &none).await.len(), 1);
    // A page of them from where the cursor says, with its total.
    let all: Vec<Row> = (0..5).map(|i| [("id".to_owned(), json!(i.to_string()))].into()).collect();
    let page = |cursor: Option<&str>, limit: Option<i64>| {
        sources::page(&SourceRequest { cursor: cursor.map(Into::into), limit, ..SourceRequest::default() }, all.clone())
    };
    let a = page(None, Some(2));
    assert_eq!((a.items.len(), a.next.as_deref(), a.total), (2, Some("2"), Some(5)));
    let a = page(Some("4"), Some(2));
    assert_eq!((a.items.len(), a.next), (1, None));
    assert!(page(Some("99"), None).items.is_empty());
}

async fn rows_subtitle(r: &Rig, rig: i64, state: &str, game: Option<&str>) -> String {
    seed(r, rig, state, game);
    let rows = r.app.rows(&ADMIN, &granted(), &r.admin, sources::RIGS, &SourceRequest::default()).await;
    rows[0]["subtitle"].as_str().unwrap().to_owned()
}

#[tokio::test(flavor = "multi_thread")]
async fn a_pcs_card_has_what_can_be_done_to_it_now_and_only_by_who_may() {
    let r = setup().await;
    let pc = pc().await;
    let v = paired(&r, &pc).await;
    let id = v.id.to_string();
    let part = |p: &str| asked(&[("rig", json!(v.id)), ("part", json!(p))]);
    // Ready: how it is, no wake, nothing to end; an administrator also gets its pages and to read again or remove.
    seed(&r, v.id, "online", None);
    let rows = r.app.rows(&ADMIN, &granted(), &r.admin, sources::RIG, &part("actions")).await;
    let state = by_id(&rows, "state");
    assert_eq!((&state["title"], &state["trailing"]), (&json!("Den PC"), &json!("Ready")));
    assert!(rows.iter().all(|x| x["id"] != "wake" && x["id"] != "quit"));
    for (row, page) in [("edit", sources::PAGE_EDIT), ("device", sources::PAGE_DEVICE)] {
        assert!(by_id(&rows, row)["route"].as_str().unwrap().starts_with(&format!("/page/{page}?item={id}&")), "{row}");
    }
    assert_eq!(by_id(&rows, "sync")["action"]["op"], sources::CMD_SYNC);
    let remove = by_id(&rows, "remove");
    assert_eq!(remove["action"]["op"], sources::CMD_REMOVE);
    assert!(remove["action"]["confirm"].as_str().unwrap().contains("Den PC"), "removing asks first");
    // Asleep and able to be woken: a wake row, for anyone who can see the PC.
    r.app.store.edit(v.id, |x| x.mac = "aa:bb:cc:dd:ee:02".into()).unwrap();
    seed(&r, v.id, "asleep", None);
    let rows = r.app.rows(&person(), &granted(), &r.admin, sources::RIG, &part("actions")).await;
    assert_eq!(by_id(&rows, "wake")["action"]["op"], sources::CMD_WAKE);
    assert_eq!(by_id(&rows, "wake")["action"]["item"], id);
    assert_eq!(by_id(&rows, "state")["trailing"], "Asleep");
    assert!(rows.iter().all(|x| !["edit", "device", "sync", "remove", "pair", "quit"].contains(&x["id"].as_str().unwrap())), "{rows:?}");
    // Running a game: an administrator may end it, and is asked first; a person who didn't start it may not.
    seed(&r, v.id, "busy", Some("Space Game"));
    let rows = r.app.rows(&ADMIN, &granted(), &r.admin, sources::RIG, &part("actions")).await;
    assert_eq!(by_id(&rows, "state")["trailing"], "Playing");
    assert_eq!(by_id(&rows, "state")["subtitle"], "Space Game is running.");
    assert_eq!(by_id(&rows, "quit")["action"]["op"], sources::CMD_QUIT);
    assert!(by_id(&rows, "quit")["action"]["confirm"].as_str().unwrap().starts_with("End what's running"));
    let rows = r.app.rows(&person(), &granted(), &r.admin, sources::RIG, &part("actions")).await;
    assert!(rows.iter().all(|x| x["id"] != "quit"));
    // Not paired: an administrator is offered to pair it, and while waiting is shown the PIN and a way to stop.
    seed(&r, v.id, "not-paired", None);
    let rows = r.app.rows(&ADMIN, &granted(), &r.admin, sources::RIG, &part("actions")).await;
    assert!(rows.iter().any(|x| x["id"] == "pair" || x["id"] == "sync"));
    let waiting = r.app.start_pair(&ADMIN, &r.admin, &id).await.unwrap();
    let rows = r.app.rows(&ADMIN, &granted(), &r.admin, sources::RIG, &part("actions")).await;
    assert_eq!(by_id(&rows, "pin")["title"], format!("PIN {}", waiting.pin));
    assert_eq!(by_id(&rows, "pair-cancel")["action"]["op"], sources::CMD_PAIR_CANCEL);
    r.app.pair_cancel(&ADMIN, &r.admin, &id).await.unwrap();
    // Anyone who may not see the PC is told nothing of it.
    assert!(r.app.rows(&person(), &granted(), &r.kid, sources::RIG, &part("actions")).await.is_empty());
    assert!(r.app.rows(&ADMIN, &granted(), &r.admin, sources::RIG, &asked(&[("rig", json!(999))])).await.is_empty());
}

#[tokio::test(flavor = "multi_thread")]
async fn the_apps_and_the_games_grid_are_each_what_they_should_be() {
    let r = setup().await;
    let pc = pc().await;
    let v = paired(&r, &pc).await;
    let lib = r.app.store.get(v.id).unwrap().library;
    // Apps (administrators): everything the PC offers, each a switch to show it in the library or not.
    let q = |part: &str, mode: &str| asked(&[("library", json!(lib)), ("part", json!(part)), ("mode", json!(mode))]);
    let apps = r.app.rows(&ADMIN, &granted(), &r.admin, sources::RIG, &q("apps", "")).await;
    assert_eq!(apps.len(), 3);
    assert_eq!(by_id(&apps, "1")["control"]["value"], true);
    assert_eq!(by_id(&apps, "2")["control"]["value"], false, "a desktop stays out until asked");
    assert_eq!(by_id(&apps, "2")["action"]["op"], sources::CMD_SHOW);
    assert_eq!(by_id(&apps, "1")["action"]["op"], sources::CMD_HIDE);
    assert_eq!(by_id(&apps, "2")["action"]["params"]["app"], "2");
    assert!(r.app.rows(&person(), &granted(), &r.admin, sources::RIG, &q("apps", "")).await.is_empty());
    // The games: by title, each "Plays on" the PC, drawn as games, and opening the player where a page can play.
    // Games with no picture have no art; with one, its id at the server's picture route.
    let games = r.app.rows(&person(), &granted(), &r.admin, sources::RIG, &q("games", "play")).await;
    assert!(games.iter().all(|g| !g.contains_key("images")), "no id, no image: {games:?}");
    r.world.lock().unwrap().items.iter_mut().for_each(|i| {
        i.pictures = Some(witty::host::ItemPictures { poster: Some("5001".into()), ..Default::default() });
    });
    let games = r.app.rows(&person(), &granted(), &r.admin, sources::RIG, &q("games", "play")).await;
    let titles: Vec<_> = games.iter().map(|g| g["title"].as_str().unwrap()).collect();
    assert_eq!(titles, ["Farm Game", "Space Game"], "by title");
    for g in &games {
        assert_eq!((&g["kind"], &g["subtitle"]), (&json!("game"), &json!("Plays on Den PC")));
        assert_eq!(g["images"]["poster"], "/api/v2/pictures/5001");
        assert!(g["route"].as_str().unwrap().starts_with("/page/wittyrigs-play?item="), "{g:?}");
        assert!(g.get("action").is_none());
    }
    // Where a page can't play (a phone or a television), a game starts on the PC.
    let games = r.app.rows(&person(), &granted(), &r.admin, sources::RIG, &q("games", "start")).await;
    for g in &games {
        assert_eq!(g["action"]["op"], sources::CMD_START);
        assert_eq!(g["action"]["item"], g["id"]);
        assert!(g.get("route").is_none());
    }
    // A person who may see no game of it sees none.
    assert!(r.app.rows(&person(), &granted(), &r.kid, sources::RIG, &q("games", "play")).await.is_empty());
}

#[tokio::test(flavor = "multi_thread")]
async fn a_games_page_has_its_cover_its_pc_and_its_ways_to_play() {
    let r = setup().await;
    let pc = pc().await;
    let v = paired(&r, &pc).await;
    let item = game_of(&r, v.id, "Space Game");
    r.world.lock().unwrap().items.iter_mut().for_each(|i| {
        i.pictures = Some(witty::host::ItemPictures { poster: Some("5001".into()), ..Default::default() });
    });
    seed(&r, v.id, "busy", Some("Space Game"));
    // The head of the page: the game, where it plays, how that PC is, and a way in to the player.
    let head = r.app.rows(&person(), &granted(), &r.admin, sources::GAME, &asked(&[("item", json!(item))])).await;
    assert_eq!(head.len(), 1);
    assert_eq!(
        (&head[0]["title"], &head[0]["subtitle"], &head[0]["kind"]),
        (&json!("Space Game"), &json!("Plays on Den PC"), &json!("game"))
    );
    assert_eq!(head[0]["overview"], "Playing: Space Game is running.");
    assert_eq!(head[0]["images"]["poster"], "/api/v2/pictures/5001");
    assert_eq!(head[0]["route"], format!("/page/wittyrigs-play?item={item}&name=Space%20Game"));
    assert!(
        r.app.rows(&person(), &granted(), &r.kid, sources::GAME, &asked(&[("item", json!(item))])).await.is_empty(),
        "a game one may not see has no page"
    );
    assert!(r.app.rows(&person(), &granted(), &r.admin, sources::GAME, &asked(&[("item", json!("nothing"))])).await.is_empty());
    // The card of its PC is found from the game.
    let card =
        r.app.rows(&person(), &granted(), &r.admin, sources::RIG, &asked(&[("game", json!(item)), ("part", json!("actions"))])).await;
    assert_eq!(by_id(&card, "state")["trailing"], "Playing");
    assert!(
        r.app
            .rows(&person(), &granted(), &r.kid, sources::RIG, &asked(&[("game", json!(item)), ("part", json!("actions"))]))
            .await
            .is_empty()
    );
    // The ways to play it for a page, and for a phone or a television.
    seed(&r, v.id, "online", None);
    let page = r.app.rows(&person(), &granted(), &r.admin, sources::PLAY, &asked(&[("item", json!(item)), ("mode", json!("page"))])).await;
    assert!(by_id(&page, "play")["route"].as_str().unwrap().starts_with("/page/wittyrigs-play?item="));
    assert_eq!(by_id(&page, "start")["action"]["op"], sources::CMD_START);
    assert!(page.iter().any(|x| x["id"] == "setup-1") && page.iter().any(|x| x["id"] == "get"));
    let client = r
        .app
        .rows(
            &person(),
            &granted(),
            &r.admin,
            sources::PLAY,
            &asked(&[("item", json!(item)), ("mode", json!("client")), ("os", json!("tvos"))]),
        )
        .await;
    assert!(client.iter().all(|x| x["id"] != "play"), "a television has no page to play in");
    assert!(client.iter().any(|x| x["id"] == "start"));
    // Asleep: the ways say so, and don't offer to start it.
    seed(&r, v.id, "asleep", None);
    let client =
        r.app.rows(&person(), &granted(), &r.admin, sources::PLAY, &asked(&[("item", json!(item)), ("mode", json!("client"))])).await;
    assert_eq!(by_id(&client, "state")["title"], "Not ready");
    assert!(client.iter().all(|x| x["id"] != "start"));
}

#[tokio::test(flavor = "multi_thread")]
async fn pcs_found_on_the_network_are_offered_to_administrators_alone() {
    let pc = pc().await;
    let found = wittycouch_gamestream::Found { name: "Den PC".into(), address: "127.0.0.1".into(), port: pc.port() };
    let r = setup_with(Tuning { found: Some(vec![found]), ..Tuning::default() }).await;
    let rows = r.app.rows(&ADMIN, &granted(), &r.admin, sources::FOUND, &SourceRequest::default()).await;
    assert_eq!(rows.len(), 1);
    let addr = format!("127.0.0.1:{}", pc.port());
    assert_eq!(rows[0]["trailing"], "Add");
    assert_eq!(rows[0]["action"]["op"], sources::CMD_ADD);
    assert_eq!((&rows[0]["action"]["item"], &rows[0]["action"]["params"]["address"]), (&json!(addr), &json!(addr)));
    assert!(r.app.rows(&person(), &granted(), &r.admin, sources::FOUND, &SourceRequest::default()).await.is_empty());
    // Once added, it isn't offered again.
    r.app.add(&ADMIN, &r.admin, &addr, "", true).await.unwrap();
    assert!(r.app.rows(&ADMIN, &granted(), &r.admin, sources::FOUND, &SourceRequest::default()).await.is_empty());
}

#[tokio::test(flavor = "multi_thread")]
async fn a_page_is_shown_while_the_network_is_still_being_searched() {
    // It takes the connection and never answers.
    let silent = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let port = silent.local_addr().unwrap().port();
    let found = wittycouch_gamestream::Found { name: "Slow PC".into(), address: "127.0.0.1".into(), port };
    let r = setup_with(Tuning { found: Some(vec![found]), ..Tuning::default() }).await;
    let none = SourceRequest::default();
    assert_eq!(r.app.refresh_sec(sources::FOUND, &none), None, "nothing is being looked for");
    let asked = std::time::Instant::now();
    let rows = r.app.rows(&ADMIN, &granted(), &r.admin, sources::FOUND, &none).await;
    assert!(asked.elapsed() < std::time::Duration::from_secs(2), "{:?}", asked.elapsed());
    assert_eq!((rows.len(), &rows[0]["id"]), (1, &json!("looking")));
    assert_eq!(r.app.refresh_sec(sources::FOUND, &none), Some(2), "asked again soon");
}

#[tokio::test(flavor = "multi_thread")]
async fn this_servers_own_sunshine_is_off_until_an_administrator_says_so() {
    let pc = pc().await;
    let r = setup_with(Tuning { local_port: pc.port(), ..Tuning::default() }).await;
    let none = SourceRequest::default();
    // Off: a switch that asks first about the licence, and says whether it is installed.
    let rows = r.app.rows(&ADMIN, &granted(), &r.admin, sources::LOCAL, &none).await;
    let on = by_id(&rows, "enabled");
    assert_eq!((&on["control"]["type"], &on["control"]["value"]), (&json!("switch"), &json!(false)));
    assert_eq!(on["action"]["op"], sources::CMD_LOCAL_ON);
    assert!(on["action"]["confirm"].as_str().unwrap().contains("GPL-3.0"));
    let installed = by_id(&rows, "installed")["subtitle"].as_str().unwrap();
    assert!(installed == "Installed on this server." || installed == "Not found on this server. Install it first.", "{installed}");
    assert!(by_id(&rows, "licence")["subtitle"].as_str().unwrap().contains("GPL-3.0"));
    assert!(by_id(&rows, "licence")["action"]["url"].as_str().unwrap().starts_with("https://"));
    assert!(rows.iter().all(|x| x["id"] != "running"), "nothing about a running one while it is off");
    // Nobody else is told anything.
    assert!(r.app.rows(&person(), &granted(), &r.admin, sources::LOCAL, &none).await.is_empty());
    assert_eq!(code(r.app.set_local(&person(), &r.admin, true).await), 403);
    // On, with Sunshine running: its library and PC exist, and the switch turns it off without asking.
    r.app.set_local(&ADMIN, &r.admin, true).await.unwrap();
    let rows = r.app.rows(&ADMIN, &granted(), &r.admin, sources::LOCAL, &none).await;
    assert_eq!(by_id(&rows, "enabled")["control"]["value"], true);
    assert_eq!(by_id(&rows, "enabled")["action"]["op"], sources::CMD_LOCAL_OFF);
    assert!(by_id(&rows, "enabled")["action"].get("confirm").is_none());
    assert_eq!(by_id(&rows, "running")["subtitle"], "Running.");
    let local = r.app.store.local_rig().expect("its PC");
    let local_id = local.id.to_string();
    assert!(rows.iter().any(|x| x["id"] == local_id && x["route"].as_str().is_some_and(|p| p.starts_with("/library/"))), "{rows:?}");
    assert_eq!(r.world.lock().unwrap().libraries.len(), 1);
    // Sunshine stopped: it says so, and what to do.
    let mut pc = pc;
    pc.close().await;
    let rows = r.app.rows(&ADMIN, &granted(), &r.admin, sources::LOCAL, &none).await;
    assert_eq!(by_id(&rows, "running")["subtitle"], "Not running. Start Sunshine on this server.");
    // Off again: its PC and library go.
    r.app.set_local(&ADMIN, &r.admin, false).await.unwrap();
    assert!(r.app.store.local_rig().is_none() && r.world.lock().unwrap().libraries.is_empty());
    assert_eq!(by_id(&r.app.rows(&ADMIN, &granted(), &r.admin, sources::LOCAL, &none).await, "enabled")["control"]["value"], false);
}

// ------------------------------------------------------------------ the settings pages (RIG-038, 039)

#[tokio::test(flavor = "multi_thread")]
async fn the_forms_hold_the_controls_their_commands_take() {
    let r = setup().await;
    let pc = pc().await;
    let v = paired(&r, &pc).await;
    let screens = read_screens();
    let takes = |op: &str| -> Vec<String> {
        let c = screens["commands"].as_array().unwrap().iter().find(|c| c["op"] == op).unwrap_or_else(|| panic!("no command {op}"));
        c["params"].as_array().into_iter().flatten().map(|p| p["name"].as_str().unwrap().to_owned()).collect()
    };
    let names = |rows: &[Row]| -> Vec<String> { rows.iter().map(|x| x["control"]["name"].as_str().unwrap().to_owned()).collect() };
    let one = |rows: &[Row], name: &str| -> Value { by_id(rows, name)["control"].clone() };
    // Add by address: the address, a name, and the say-so for the internet.
    let add = r.app.rows(&ADMIN, &granted(), &r.admin, sources::ADD_FORM, &SourceRequest::default()).await;
    assert_eq!(names(&add), takes(sources::CMD_NEW));
    assert_eq!(one(&add, "confirmPublic")["type"], "switch");
    assert!(r.app.rows(&person(), &granted(), &r.admin, sources::ADD_FORM, &SourceRequest::default()).await.is_empty());
    // Change a PC: filled with what it is now, and an away-from-home address.
    let req = asked(&[("rig", json!(v.id))]);
    let edit = r.app.rows(&ADMIN, &granted(), &r.admin, sources::EDIT_FORM, &req).await;
    let mut have = names(&edit);
    have.sort();
    let mut want = takes(sources::CMD_UPDATE);
    want.sort();
    assert_eq!(have, want);
    assert_eq!(one(&edit, "name")["value"], "Den PC");
    assert_eq!(one(&edit, "address")["value"], "127.0.0.1");
    assert_eq!(one(&edit, "remoteAddress")["value"], "");
    assert!(r.app.rows(&person(), &granted(), &r.admin, sources::EDIT_FORM, &req).await.is_empty());
    assert!(r.app.rows(&ADMIN, &granted(), &r.admin, sources::EDIT_FORM, &asked(&[("rig", json!(999))])).await.is_empty());
    // Pair a streaming app: the PIN, a name, and the host's own login, whose password is a secret.
    let dev = r.app.rows(&ADMIN, &granted(), &r.admin, sources::DEVICE_FORM, &req).await;
    assert_eq!(names(&dev), takes(sources::CMD_DEVICE));
    assert_eq!(one(&dev, "password")["secret"], true);
    assert_eq!(one(&dev, "password")["value"], "");
    assert!(r.app.rows(&person(), &granted(), &r.admin, sources::DEVICE_FORM, &req).await.is_empty());
    // Every control a form shows is sent: the form saves exactly what the route reads.
    let api = read_json("api.json");
    for (op, schema) in [(sources::CMD_NEW, "AddRig"), (sources::CMD_UPDATE, "UpdateRig"), (sources::CMD_DEVICE, "DevicePin")] {
        let props: Vec<_> = api["components"]["schemas"][schema]["properties"]
            .as_object()
            .unwrap_or_else(|| panic!("no schema {schema}"))
            .keys()
            .cloned()
            .collect();
        for n in takes(op) {
            assert!(props.contains(&n), "{op}: {n} is not in {schema}: {props:?}");
        }
    }
}

fn read_json(f: &str) -> Value {
    serde_json::from_str(&std::fs::read_to_string(format!("{}/../../{f}", env!("CARGO_MANIFEST_DIR"))).unwrap()).unwrap()
}

fn read_screens() -> Value {
    read_json("screens.json")
}

#[test]
fn every_page_asks_sources_that_exist_and_has_something_to_select() {
    let screens = read_screens();
    let sources: Vec<&str> = screens["sources"].as_array().unwrap().iter().map(|s| s["type"].as_str().unwrap()).collect();
    assert_eq!(sources.len(), sources::ALL.len(), "a source no code answers, or one the screens don't name");
    for want in sources::ALL {
        assert!(sources.contains(&want), "{want}");
    }
    fn walk<'a>(n: &'a Value, out: &mut Vec<&'a Value>) {
        out.push(n);
        for c in n["children"].as_array().into_iter().flatten() {
            walk(c, out);
        }
    }
    let ids: Vec<&str> = screens["pages"].as_array().unwrap().iter().map(|p| p["id"].as_str().unwrap()).collect();
    for page in [sources::PAGE_RIG, sources::PAGE_PLAY, sources::PAGE_GAME, sources::PAGE_ADD, sources::PAGE_EDIT, sources::PAGE_DEVICE] {
        assert!(ids.contains(&page), "{page}");
    }
    for page in screens["pages"].as_array().unwrap() {
        let mut nodes = Vec::new();
        for s in page["sections"].as_array().unwrap() {
            walk(s, &mut nodes);
        }
        let id = page["id"].as_str().unwrap();
        assert!(
            !nodes.iter().any(|n| n["component"] == "NativeView" && n["props"]["view"] == "wittyrigs.manage"),
            "{id}: the web page for managing is gone"
        );
        for n in &nodes {
            if let Some(src) = n["source"]["type"].as_str() {
                assert!(sources.contains(&src), "{id}: {src}");
            }
        }
        // Something a television remote can select, and something every person is shown.
        let selectable = nodes.iter().any(|n| {
            matches!(n["component"].as_str(), Some("Grid" | "List" | "Form" | "Banner" | "Button" | "Notice"))
                && n["props"]["focusable"] != false
        });
        assert!(selectable, "{id}");
        assert!(nodes.iter().any(|n| n["when"]["admin"].is_null()), "{id}: nothing for those who aren't administrators");
        // Pages of covers and rows carry the key legend, which draws a controller's, keyboard's or remote's own buttons.
        if [sources::PAGE_RIG, sources::PAGE_GAME, "wittyrigs"].contains(&id) {
            assert!(nodes.iter().any(|n| n["component"] == "Dock" && n["props"]["legend"] == true), "{id}: no key legend");
        }
    }
    // The grids of games are focusable cards, drawn as games.
    let rig = screens["pages"].as_array().unwrap().iter().find(|p| p["id"] == sources::PAGE_RIG).unwrap();
    let mut nodes = Vec::new();
    for s in rig["sections"].as_array().unwrap() {
        walk(s, &mut nodes);
    }
    let grids: Vec<_> = nodes.iter().filter(|n| n["component"] == "Grid").collect();
    assert_eq!(grids.len(), 2, "one to play in the page, one to start on the PC");
    for g in grids {
        assert_eq!((&g["props"]["cardStyle"], &g["props"]["focusable"]), (&json!("game"), &json!(true)));
        assert!(g["props"]["emptyText"].as_str().unwrap().contains("paired"), "an empty one says what to do");
    }
}

#[tokio::test]
async fn the_media_plan_is_the_udp_grant_or_none() {
    use witty::host::{
        Grant, Grants, PortRange,
        PortRangeProtocol::{Tcp, Udp},
    };
    let lan = "network.listen.lan";
    let grant = |capability: &str, granted: bool, protocol, port: i64| Grants {
        grants: vec![Grant {
            capability: capability.into(),
            granted,
            ports: vec![PortRange { protocol, from: port, to: port }],
            ..Grant::default()
        }],
    };
    let rig = setup().await;
    let plan = |g: &Grants| rig.app.media_plan(&Settings { media_port: g.port(lan, Udp), ..Settings::default() });
    let udp = plan(&grant(lan, true, Udp, 40000));
    assert_eq!(udp.port, Some(40000), "granted UDP is that port");
    for (what, g) in [
        ("no grant", Grants::default()),
        ("refused", grant(lan, false, Udp, 40000)),
        ("the wrong capability", grant("network", true, Udp, 40000)),
        ("TCP only", grant(lan, true, Tcp, 5000)),
    ] {
        let p = plan(&g);
        assert_eq!(p.port, None, "{what}: no UDP, so no playing in the page");
    }
}

/// A request from outside the server's own network, with UDP granted.
fn from_away() -> Settings {
    Settings { away: true, ..granted() }
}

/// The settings with UDP granted (any free port, which only a test asks for).
fn granted() -> Settings {
    Settings { media_port: Some(0), ..Settings::default() }
}

#[tokio::test(flavor = "multi_thread")]
async fn with_no_udp_grant_a_game_does_not_play_in_the_page_and_says_why() {
    let r = setup().await;
    let pc = pc().await;
    let v = paired(&r, &pc).await;
    let item = game_of(&r, v.id, "Space Game");
    let none = Settings::default();
    assert_eq!(none.media_port, None);
    let web = Device { client: "browser".into(), os: "windows".into() };
    // The plan: with a grant the page plays, with none that way is left out and the others stay.
    let with = r.app.play_plan(&person(), &granted(), &r.admin, &item, web.clone()).await.unwrap();
    assert_eq!(with.methods[0].kind, "client");
    let without = r.app.play_plan(&person(), &none, &r.admin, &item, web).await.unwrap();
    assert!(without.methods.iter().all(|m| m.kind != "client"), "{:?}", without.methods);
    assert!(without.methods.iter().any(|m| m.kind == "steps"), "the other ways stay");
    // The game's rows: no way into the player, but it can still be started on the PC.
    let play =
        SourceRequest { params: [("item".to_owned(), json!(item)), ("mode".to_owned(), json!("page"))].into(), ..Default::default() };
    let rows = r.app.rows(&person(), &none, &r.admin, sources::PLAY, &play).await;
    assert!(rows.iter().all(|x| x["id"] != "play"), "no Play here: {rows:?}");
    assert!(rows.iter().any(|x| x["id"] == "start"), "{rows:?}");
    let head = r.app.rows(&person(), &none, &r.admin, sources::GAME, &play).await;
    assert!(!head[0].contains_key("route"), "{head:?}");
    // Starting one in the page anyway is refused with a problem that says what to do.
    let e = r.app.stream(&person(), &none, &r.admin, &item, PlayRequest::default()).await.map(drop).expect_err("refused");
    assert_eq!(e.status, 409);
    let body = e.body();
    assert_eq!(body["code"], "udp-not-granted");
    assert_eq!(body["title"], "Playing in the page isn't allowed on this server");
    assert_eq!(body["detail"], "It needs UDP port 46800 (46801 for game rigs).");
    assert_eq!(body["fix"], "The server's owner can allow it in the module's permissions.");
    assert!(r.app.stream(&person(), &granted(), &r.admin, &item, PlayRequest::default()).await.is_ok(), "a grant lets it start");
}

#[test]
fn a_command_answers_with_an_answer_never_nothing() {
    use crate::commands::update_of;
    assert_eq!(serde_json::to_value(witty::Answer::refresh()).unwrap()["refresh"], true);
    assert_eq!(serde_json::to_value(witty::Answer::errors([("address", "Not a PC")])).unwrap()["errors"], json!({"address": "Not a PC"}));
    let q = witty::module::CommandRequest {
        params: [
            ("name", json!("Den")),
            ("address", json!(" ")),
            ("mac", json!("")),
            ("remoteAddress", json!("")),
            ("confirmPublic", json!(true)),
        ]
        .into_iter()
        .map(|(k, v)| (k.to_owned(), v))
        .collect(),
        ..Default::default()
    };
    let u = update_of(&q);
    assert_eq!(
        (u.name.as_deref(), u.address, u.mac, u.remote_address.as_deref(), u.confirm_public),
        (Some("Den"), None, None, Some(""), true)
    );
}

#[test]
fn a_persons_own_play_settings_are_read_and_held_to_their_limits() {
    use crate::settings::Settings;
    use serde_json::json;
    use wittycouch::play::PlayRequest as P;
    let host = |person: &[(&str, serde_json::Value)]| witty::host::Settings {
        values: Default::default(),
        person: person.iter().map(|(k, v)| ((*k).to_owned(), v.clone())).collect(),
        ..Default::default()
    };
    assert_eq!(Settings::from_host(&host(&[])).chosen, P::default(), "nothing chosen: the device's own defaults hold");
    let mine =
        Settings::from_host(&host(&[("playHeight", json!(1440)), ("playFrameRate", json!(90)), ("playBitrate", json!(50_000))])).chosen;
    assert_eq!(mine, P { width: 0, height: 1440, fps: 90, bitrate: 50_000 });
    let c = P::default().or_chosen(mine).for_device(None).clean();
    assert_eq!((c.width, c.height, c.fps, c.bitrate), (2560, 1440, 90, 50_000));
    let bad =
        Settings::from_host(&host(&[("playHeight", json!(5)), ("playFrameRate", json!(1)), ("playBitrate", json!(10_000_000))])).chosen;
    assert_eq!(bad, P::default(), "values outside the limits are no choice");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_pcs_games_are_shared_only_with_whom_may_see_them() {
    let r = setup().await;
    let pc = pc().await;
    paired(&r, &pc).await;
    let shared = r.app.shared_games(&person(), &granted(), &r.admin).await;
    assert_eq!(shared["pcs"], 1);
    let titles: Vec<_> = shared["games"].as_array().unwrap().iter().map(|g| g["title"].as_str().unwrap()).collect();
    assert_eq!(titles.len(), 2);
    for g in shared["games"].as_array().unwrap() {
        assert_eq!((&g["pc"], &g["page"]), (&json!("Den PC"), &json!("wittyrigs-play")));
    }
    // A profile that may see none of the games, or may not use games, is told of nothing.
    assert_eq!(r.app.shared_games(&person(), &granted(), &r.kid).await, json!({ "games": [], "pcs": 0 }));
    let barred = Who { id: "2".into(), admin: false, limits: vec!["games".into()] };
    assert_eq!(r.app.shared_games(&barred, &granted(), &r.admin).await, json!({ "games": [], "pcs": 0 }));
}
