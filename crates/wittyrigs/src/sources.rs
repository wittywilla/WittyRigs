// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors

//! The data behind the Game PCs screens (screens.json), which every app draws, a television's
//! included: the PCs a person can see, one PC and what can be done to it, the PCs found on the
//! network, this server's own Sunshine, and the ways to play one game. The commands the rows carry
//! call the module's routes (api.json) by operation. No row says where a PC is.

use crate::{
    app::App,
    library::Hosts,
    rigs::RigView,
    settings::Who,
    store::Rig,
    ways::{self, Device},
};
use serde_json::{Value, json};
use std::collections::BTreeMap;
use witty::{
    host::ListItemsParams,
    module::{SourceAnswer, SourceRequest},
};
use wittycouch_gamestream::DEFAULT_PORT;

/// The PCs a person can see, each opening its page.
pub const RIGS: &str = "wittyrigs.rigs";
/// One PC: how it is, what can be done to it, its games, its apps.
pub const RIG: &str = "wittyrigs.rig";
/// PCs answering on this server's network, each with Add.
pub const FOUND: &str = "wittyrigs.found";
/// This server's own Sunshine.
pub const LOCAL: &str = "wittyrigs.local";
/// The ways to play one game.
pub const PLAY: &str = "wittyrigs.play";

/// The page of one PC.
pub const PAGE_RIG: &str = "wittyrigs-rig";
/// The page that plays a game.
pub const PAGE_PLAY: &str = "wittyrigs-play";

/// Wake a PC.
pub const CMD_WAKE: &str = "wittyrigs.rig.wake";
/// End what is running on a PC.
pub const CMD_QUIT: &str = "wittyrigs.rig.quit";
/// Start pairing.
pub const CMD_PAIR: &str = "wittyrigs.rig.pair";
/// Stop pairing.
pub const CMD_PAIR_CANCEL: &str = "wittyrigs.rig.pairCancel";
/// Read a PC's games again.
pub const CMD_SYNC: &str = "wittyrigs.rig.sync";
/// Remove a PC.
pub const CMD_REMOVE: &str = "wittyrigs.rig.remove";
/// Add a PC found on the network.
pub const CMD_ADD: &str = "wittyrigs.rig.add";
/// Put an app in the library.
pub const CMD_SHOW: &str = "wittyrigs.app.show";
/// Take an app out of the library.
pub const CMD_HIDE: &str = "wittyrigs.app.hide";
/// Start a game on its PC.
pub const CMD_START: &str = "wittyrigs.game.start";
/// Offer this server's own Sunshine.
pub const CMD_LOCAL_ON: &str = "wittyrigs.local.on";
/// Stop offering it.
pub const CMD_LOCAL_OFF: &str = "wittyrigs.local.off";

type Row = BTreeMap<String, Value>;

fn row(id: &str, title: &str, subtitle: &str, icon: &str) -> Row {
    let mut r: Row = [("id", json!(id)), ("kind", json!("view")), ("title", json!(title)), ("icon", json!(icon))]
        .into_iter()
        .map(|(k, v)| (k.to_owned(), v))
        .collect();
    if !subtitle.is_empty() {
        r.insert("subtitle".into(), json!(subtitle));
    }
    r
}

fn trailing(mut r: Row, t: &str) -> Row {
    r.insert("trailing".into(), json!(t));
    r
}

/// A row that runs a command on a PC (or a game); `with` names more of its parameters.
fn command(mut r: Row, op: &str, id: &str, confirm: &str, with: &[(&str, &str)]) -> Row {
    let mut params = json!({ "id": id });
    for (k, v) in with {
        params[*k] = json!(v);
    }
    let mut a = json!({ "type": "command", "op": op, "item": id, "params": params });
    if !confirm.is_empty() {
        a["confirm"] = json!(confirm);
    }
    r.insert("action".into(), a);
    r
}

/// A page of rows, from where the request's cursor says.
pub fn page(req: &SourceRequest, all: Vec<Row>) -> SourceAnswer {
    let start = req.cursor.as_deref().and_then(|c| c.parse::<usize>().ok()).unwrap_or(0).min(all.len());
    let left = all.len() - start;
    let take = match req.limit {
        Some(l) if l > 0 => usize::try_from(l).map_or(left, |l| l.min(left)),
        _ => left,
    };
    let total = all.len();
    let items: Vec<Row> = all.into_iter().skip(start).take(take).collect();
    let end = start + items.len();
    SourceAnswer { next: (end < total).then(|| end.to_string()), items, total: Some(i64::try_from(total).unwrap_or(i64::MAX)) }
}

fn escape(s: &str) -> String {
    s.bytes().fold(String::new(), |mut o, b| {
        if b.is_ascii_alphanumeric() || b"-_.~".contains(&b) {
            o.push(char::from(b));
        } else {
            o.push_str(&format!("%{b:02X}"));
        }
        o
    })
}

/// What a PC's state is called in a row's end.
pub fn state_label(state: &str) -> &'static str {
    match state {
        "online" => "Ready",
        "busy" => "Playing",
        "asleep" => "Asleep",
        "no-sunshine" => "Sunshine off",
        "not-paired" => "Not paired",
        _ => "Needs a look",
    }
}

fn line(v: &RigView) -> String {
    match &v.current_game {
        Some(g) if !g.is_empty() => format!("{g} is running."),
        _ => v.message.clone(),
    }
}

fn param(req: &SourceRequest, k: &str) -> String {
    match req.params.get(k) {
        Some(Value::String(s)) => s.clone(),
        Some(Value::Number(n)) => n.to_string(),
        _ => String::new(),
    }
}

fn rig_row(v: &RigView) -> Row {
    let mut r = trailing(row(&v.id.to_string(), &v.name, &line(v), "devices"), state_label(&v.state));
    r.insert("route".into(), json!(format!("/page/{PAGE_RIG}?item={}&name={}", escape(&v.library_id), escape(&v.name))));
    r
}

impl App {
    /// The rows of a source, for this person.
    pub async fn rows(&self, who: &Who, h: &Hosts, source: &str, req: &SourceRequest) -> Vec<Row> {
        if !who.allowed() {
            return Vec::new();
        }
        match source {
            RIGS => self.rig_list_rows(who, h).await,
            RIG => {
                let rig = match (param(req, "rig").parse::<i64>(), param(req, "library")) {
                    (Ok(id), _) => self.store.get(id),
                    (_, lib) if !lib.is_empty() => self.store.by_library(&lib),
                    _ => None,
                };
                let Some(rig) = rig else { return Vec::new() };
                if !self.visible(who, h, &rig).await {
                    return Vec::new();
                }
                match param(req, "part").as_str() {
                    "games" => self.game_rows(h, &rig, &param(req, "mode")).await,
                    "apps" if who.admin => app_rows(&rig),
                    "apps" => Vec::new(),
                    _ => self.action_rows(who, &rig).await,
                }
            }
            FOUND if who.admin => self.found_rows(who).await,
            LOCAL if who.admin => self.local_rows(who, h).await,
            PLAY => self.play_rows(who, h, req).await,
            _ => Vec::new(),
        }
    }

    async fn rig_list_rows(&self, who: &Who, h: &Hosts) -> Vec<Row> {
        // `rigs` reads again the games of PCs seen on, which `sync_soon` needs an `Arc` for.
        let all = self.store.rigs();
        let mut out = Vec::new();
        for rig in all {
            if self.visible(who, h, &rig).await {
                out.push(rig_row(&self.view_of(who, &rig).await));
            }
        }
        out
    }

    async fn found_rows(&self, who: &Who) -> Vec<Row> {
        let Ok(list) = self.find(who).await else { return Vec::new() };
        list.iter()
            .filter(|f| !f.added)
            .map(|f| {
                let addr = if f.port != 0 && f.port != DEFAULT_PORT { format!("{}:{}", f.address, f.port) } else { f.address.clone() };
                let mut r = trailing(row(&format!("found-{addr}"), &f.name, &format!("Sunshine {}", f.version), "plus"), "Add");
                r.insert(
                    "action".into(),
                    json!({ "type": "command", "op": CMD_ADD, "item": addr, "params": { "address": addr } }),
                );
                r
            })
            .collect()
    }

    async fn local_rows(&self, who: &Who, h: &Hosts) -> Vec<Row> {
        let Ok(st) = self.local_state(who, h).await else { return Vec::new() };
        let op = if st.enabled { CMD_LOCAL_OFF } else { CMD_LOCAL_ON };
        let mut switch = row(
            "enabled",
            "Offer this server's games",
            "Its Sunshine's games become a library, played like any game PC's.",
            "settings",
        );
        switch.insert("control".into(), json!({ "type": "switch", "value": st.enabled }));
        switch.insert("action".into(), json!({ "type": "command", "op": op, "item": "local", "params": {} }));
        let installed = if st.installed.is_empty() {
            format!("Not found on this server. Install Sunshine ({}) from {}.", st.license, st.source)
        } else {
            "Installed on this server.".to_owned()
        };
        let mut out = vec![switch, row("installed", "Sunshine", &installed, "info")];
        if st.enabled {
            let running = if st.running { "Running." } else { "Not running. Start Sunshine on this server." };
            out.push(row("running", "Sunshine on this server", running, "info"));
            if let Some(v) = &st.rig {
                out.push(rig_row(v));
            }
        }
        out
    }

    /// What can be done to a PC now.
    async fn action_rows(&self, who: &Who, rig: &Rig) -> Vec<Row> {
        let v = self.view_of(who, rig).await;
        let id = rig.id.to_string();
        let mut out = vec![trailing(row("state", &rig.name, &line(&v), "devices"), state_label(&v.state))];
        if v.can_wake {
            out.push(command(
                row("wake", "Wake it up", "Sends a wake-up signal. A PC usually takes under a minute, if Wake-on-LAN is on.", "plug"),
                CMD_WAKE,
                &id,
                "",
                &[],
            ));
        }
        if v.can_quit {
            out.push(command(
                row("quit", "End what's running", v.current_game.as_deref().unwrap_or(""), "warning"),
                CMD_QUIT,
                &id,
                &format!("End what's running on {}?", rig.name),
                &[],
            ));
        }
        if !who.admin {
            return out;
        }
        let p = self.pairing_of(rig.id);
        if p.state == "waiting" {
            out.push(row(
                "pin",
                &format!("PIN {}", p.pin),
                "On that PC, open Sunshine's web page, go to PIN, and type it. Don't pair over a network you don't trust.",
                "info",
            ));
            out.push(command(row("pair-cancel", "Stop pairing", "", "history"), CMD_PAIR_CANCEL, &id, "", &[]));
        } else if !v.paired || matches!(v.state.as_str(), "not-paired" | "cert-changed") {
            let sub = if p.state == "failed" && !p.message.is_empty() { p.message } else { "Shows a PIN to type into Sunshine on that PC.".into() };
            let title = if v.paired { "Pair again" } else { "Pair this PC" };
            out.push(command(row("pair", title, &sub, "plus"), CMD_PAIR, &id, "", &[]));
        } else {
            out.push(command(
                row("sync", "Read its games again", &format!("What {} offers now", rig.name), "history"),
                CMD_SYNC,
                &id,
                "",
                &[],
            ));
        }
        out.push(command(
            row("remove", &format!("Remove {}", rig.name), "Forgets this PC, its library and its games.", "warning"),
            CMD_REMOVE,
            &id,
            &format!("Remove {}, its library and its games?", rig.name),
            &[],
        ));
        out
    }

    /// A PC's games this person may see: each opens the player, or starts the game on the PC.
    async fn game_rows(&self, h: &Hosts, rig: &Rig, mode: &str) -> Vec<Row> {
        let q = ListItemsParams { library: Some(rig.library.clone()), limit: Some(500), ..ListItemsParams::default() };
        let Ok(page) = h.me.list_items(&q).await else { return Vec::new() };
        page.items
            .iter()
            .map(|it| {
                let mut r = row(&it.id, &it.title, "", "game");
                r.insert("kind".into(), json!("game"));
                if mode == "play" {
                    r.insert("route".into(), json!(format!("/page/{PAGE_PLAY}?item={}&name={}", it.id, escape(&it.title))));
                    r
                } else {
                    r.insert("subtitle".into(), json!(format!("Starts it on {}; then Resume in Moonlight.", rig.name)));
                    command(r, CMD_START, &it.id, "", &[])
                }
            })
            .collect()
    }

    /// The ways to play one game, for a kind of app (`mode`: `page` where a page can play, else `client`).
    async fn play_rows(&self, who: &Who, h: &Hosts, req: &SourceRequest) -> Vec<Row> {
        let item = param(req, "item");
        let (mode, os) = (param(req, "mode"), param(req, "os"));
        let dev = Device { client: if mode == "page" { "browser".into() } else { "android".into() }, os: os.clone(), away: false };
        let Ok(v) = self.play_plan(who, h, &item, dev).await else { return Vec::new() };
        let mut out = Vec::new();
        if !v.ready {
            out.push(row("state", "Not ready", &v.message, "warning"));
        }
        if mode == "page" && v.methods.iter().any(|m| m.kind == "client") {
            let mut r = row("play", "Play here", "Plays in this page, with a controller, keyboard, mouse or touch.", "play");
            r.insert(
                "route".into(),
                json!(format!("/page/{PAGE_PLAY}?item={}&name={}", item, escape(&v.game.title))),
            );
            out.push(r);
        }
        if v.ready {
            out.push(command(
                row("start", "Start it on the PC", "Then open Moonlight, choose the PC and the game, and Resume.", "game"),
                CMD_START,
                &item,
                "",
                &[],
            ));
        }
        let first = format!(
            "First time: open Moonlight, choose {}, and type the PIN it shows in Sunshine on that PC, or ask whoever runs this server.",
            v.rig.name
        );
        out.push(row("setup", "Set up Moonlight", &first, "info"));
        let install = ways::install_for(&os).or_else(|| ways::install_for("windows"));
        if let Some(i) = install {
            let name = if os.is_empty() { "Get Moonlight".to_owned() } else { format!("Get {}", i.name) };
            let mut r = row("get", &name, &format!("{} ({})", i.note_or("A free program"), i.license), "download");
            r.insert("url".into(), json!(i.url));
            out.push(r);
        }
        out
    }
}

impl ways::Install {
    fn note_or(&self, other: &str) -> String {
        if self.note.is_empty() { other.to_owned() } else { self.note.clone() }
    }
}

/// Everything a PC offers, each a switch: in its library or not.
fn app_rows(rig: &Rig) -> Vec<Row> {
    let id = rig.id.to_string();
    crate::apps::views_of(rig)
        .into_iter()
        .map(|a| {
            let mut r = row(&a.id.to_string(), &a.title, "", "game");
            r.insert("control".into(), json!({ "type": "switch", "value": a.shown }));
            command(r, if a.shown { CMD_HIDE } else { CMD_SHOW }, &id, "", &[("app", &a.id.to_string())])
        })
        .collect()
}
