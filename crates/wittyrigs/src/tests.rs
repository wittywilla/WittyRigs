// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors

//! The module against a fake PC (the shared fake Sunshine) and a fake host that keeps libraries,
//! as the real one would: nothing leaves this machine, and nothing is played.

use crate::{
    app::{App, Tuning},
    apps::desktop_like,
    library::{self, Hosts},
    settings::{Settings, Who},
    store::Store,
    sunshine,
    ways::{self, Device, Target},
};
use std::{
    collections::BTreeMap,
    sync::{Arc, Mutex},
    time::Duration,
};
use witty::{
    HostClient, Problem, host,
    host::HostApi,
    rt::{self, Caller, Http},
    socket,
};
use wittycouch::relay::real_launcher;
use wittycouch_gamestream::fake::{App as FakeApp, Sunshine};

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
        let l = host::Library { id: format!("L{}", w.next), name: b.name, kind: b.kind };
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
    async fn put_item_image(&self, _: String, _h: axum::http::HeaderMap, id: String, _kind: String, _data: Vec<u8>) -> Result<(), Problem> {
        *self.world().images.entry(id).or_default() += 1;
        Ok(())
    }
    async fn delete_item_image(&self, _: String, id: String, _kind: String) -> Result<(), Problem> {
        self.world().images.remove(&id);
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

struct Rig {
    app: Arc<App>,
    world: Arc<Mutex<World>>,
    admin: Hosts,
    kid: Hosts,
    _dir: tempfile::TempDir,
}

async fn setup() -> Rig {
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
    let app = App::new(data.clone(), Store::open(&data).unwrap(), real_launcher(), Tuning::default());
    Rig { app, world, admin: mk("admin"), kid: mk("kid"), _dir: dir }
}

const ADMIN: Who = Who { id: 1, admin: true, limits: Vec::new() };
fn person() -> Who {
    Who { id: 2, admin: false, limits: Vec::new() }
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
        if r.app.pairing_of(v.id).state == "paired" && !r.world.lock().unwrap().items.is_empty() {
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
        r.app.play_plan(&person(), &r.admin, &item, Device { client: "browser".into(), os: "windows".into(), away: false }).await.unwrap();
    assert!(plan.ready);
    assert_eq!(plan.methods[0].kind, "client");
    assert!(plan.methods.iter().any(|m| m.kind == "steps"));
    // Away from home with no address set: nothing a client app could use.
    let away =
        r.app.play_plan(&person(), &r.admin, &item, Device { client: "desktop".into(), os: "mac".into(), away: true }).await.unwrap();
    assert!(away.methods.iter().all(|m| m.args.is_empty() && m.text.is_empty()));
    assert!(!away.message.contains("127.0.0.1"));
    // Someone who may not see the game gets nothing.
    assert!(r.app.play_plan(&person(), &r.kid, &item, Device::default()).await.is_err());
    // Starting it on the PC records who started it, who may then end it.
    r.app.start_on_pc(&person(), &r.admin, &item).await.unwrap();
    assert_eq!(pc.running(), 1);
    let other = Who { id: 3, admin: false, limits: Vec::new() };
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
    assert_eq!(Settings::from_values(&v("udpPort", 80.into())).udp_port, 0);
    assert_eq!(Settings::from_values(&v("udpPort", 40000.into())).udp_port, 40000);
}

#[test]
fn screens_run_commands_the_routes_have() {
    let read = |f: &str| -> serde_json::Value {
        serde_json::from_str(&std::fs::read_to_string(format!("{}/../../{f}", env!("CARGO_MANIFEST_DIR"))).unwrap()).unwrap()
    };
    let (screens, api) = (read("screens.json"), read("api.json"));
    let ops: Vec<&str> = api["paths"]
        .as_object()
        .unwrap()
        .values()
        .flat_map(|p| p.as_object().unwrap().values())
        .filter_map(|o| o["operationId"].as_str())
        .collect();
    for c in screens["commands"].as_array().unwrap() {
        assert!(ops.contains(&c["call"].as_str().unwrap()), "{}", c["op"]);
    }
    let pages: Vec<&str> = screens["pages"].as_array().unwrap().iter().map(|p| p["id"].as_str().unwrap()).collect();
    for id in [crate::sources::PAGE_RIG, crate::sources::PAGE_PLAY] {
        assert!(pages.contains(&id), "{id}");
    }
    let _ = library::KIND;
}
