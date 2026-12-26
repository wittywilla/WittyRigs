// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors

//! The data behind the Game PCs screens (screens.json), which every app draws, a television's
//! included: the PCs a person can see, one PC and what can be done to it, the PCs found on the
//! network, this server's own game-streaming host, and the ways to play one game. The commands the rows carry
//! call the module's routes (api.json) by operation. No row says where a PC is, except the ways to
//! play one game: like the play route's answer, they carry the address a person's own Moonlight
//! needs (at home, or the one set for away), and none when nothing would reach it.

use crate::{
    app::App,
    library::{self, Hosts},
    rigs::{FoundView, RigView},
    settings::{Settings, Who},
    store::Rig,
    streams::{self, PlayView},
    ways::{self, Device, Target},
};
use serde_json::{Value, json};
use std::{
    collections::BTreeMap,
    sync::Arc,
    time::{Duration, Instant},
};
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
/// This server's own game-streaming host.
pub const LOCAL: &str = "wittyrigs.local";
/// The ways to play one game.
pub const PLAY: &str = "wittyrigs.play";
/// One game, as the top of its page draws it.
pub const GAME: &str = "wittyrigs.game";
/// The controls that add a PC by its address.
pub const ADD_FORM: &str = "wittyrigs.addForm";
/// The controls that change a PC's name and addresses.
pub const EDIT_FORM: &str = "wittyrigs.editForm";
/// The controls that pair a streaming app with a PC.
pub const DEVICE_FORM: &str = "wittyrigs.deviceForm";

/// The library page of one PC (kind `library`, for libraries of kind `rig`).
#[cfg(test)]
pub const PAGE_RIG: &str = "wittyrigs-rig";
/// The page that plays a game.
pub const PAGE_PLAY: &str = "wittyrigs-play";
/// The page of a game's ways to play.
#[cfg(test)]
pub const PAGE_GAME: &str = "wittyrigs-game";
/// The page that adds a PC by its address.
#[cfg(test)]
pub const PAGE_ADD: &str = "wittyrigs-add";
/// The page that changes a PC's name and addresses.
pub const PAGE_EDIT: &str = "wittyrigs-edit";
/// Every source screens.json names, all of which the module has to answer.
pub const ALL: [&str; 9] = [RIGS, RIG, FOUND, LOCAL, PLAY, GAME, ADD_FORM, EDIT_FORM, DEVICE_FORM];

/// The page that pairs a streaming app with a PC.
pub const PAGE_DEVICE: &str = "wittyrigs-device";

/// Wake a PC.
pub const CMD_WAKE: &str = "wittyrigs:rig.wake";
/// End what is running on a PC.
pub const CMD_QUIT: &str = "wittyrigs:rig.quit";
/// Start pairing.
pub const CMD_PAIR: &str = "wittyrigs:rig.pair";
/// Stop pairing.
pub const CMD_PAIR_CANCEL: &str = "wittyrigs:rig.pairCancel";
/// Read a PC's games again.
pub const CMD_SYNC: &str = "wittyrigs:rig.sync";
/// Remove a PC.
pub const CMD_REMOVE: &str = "wittyrigs:rig.remove";
/// Add a PC found on the network.
pub const CMD_ADD: &str = "wittyrigs:rig.add";
/// Put an app in the library.
pub const CMD_SHOW: &str = "wittyrigs:app.show";
/// Take an app out of the library.
pub const CMD_HIDE: &str = "wittyrigs:app.hide";
/// Start a game on its PC.
pub const CMD_START: &str = "wittyrigs:game.start";
/// Add a PC by the address typed.
#[cfg(test)]
pub const CMD_NEW: &str = "wittyrigs:rig.new";
/// Change a PC's name and addresses.
#[cfg(test)]
pub const CMD_UPDATE: &str = "wittyrigs:rig.update";
/// Pair a streaming app with a PC.
#[cfg(test)]
pub const CMD_DEVICE: &str = "wittyrigs:rig.device";
/// Offer this server's own game-streaming host.
pub const CMD_LOCAL_ON: &str = "wittyrigs:local.on";
/// Stop offering it.
pub const CMD_LOCAL_OFF: &str = "wittyrigs:local.off";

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

/// How soon a PC's card is asked for again, in seconds.
const REFRESH_SEC: i64 = 15;
/// And how soon after a wake-up signal, or while pairing.
const REFRESH_SOON_SEC: i64 = 4;
/// For how long after a wake-up signal it stays that soon.
const WOKEN_FOR: Duration = Duration::from_secs(2 * 60);
/// How long a page waits for a search of the network before it is shown without it.
const PAGE_WAIT: Duration = Duration::from_millis(400);
/// How long what a search found is good for.
const LOOK_LIFE: Duration = Duration::from_secs(10);
/// How soon a page asks again while the network is still being searched, in seconds.
const REFRESH_LOOKING_SEC: i64 = 2;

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
    SourceAnswer {
        next: (end < total).then(|| end.to_string()),
        items,
        total: Some(i64::try_from(total).unwrap_or(i64::MAX)),
        ..Default::default()
    }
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
        "no-sunshine" => "Host off",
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
    r.insert("route".into(), json!(format!("/library/{}", escape(&v.library_id))));
    r
}

impl App {
    /// When an app should ask a source again: for the PCs' cards (the list, and one PC's "what can
    /// be done"), every 15 seconds, and every 4 for two minutes after a wake-up or while pairing; and for
    /// the PCs on the network, every 2 while they are being looked for.
    pub fn refresh_sec(&self, source: &str, req: &SourceRequest) -> Option<i64> {
        if source == FOUND {
            return self.st().looking.then_some(REFRESH_LOOKING_SEC);
        }
        let actions = source == RIG && matches!(param(req, "part").as_str(), "" | "actions");
        if !(source == RIGS || actions) {
            return None;
        }
        let one = param(req, "rig").parse::<i64>().ok().or_else(|| self.store.by_library(&param(req, "library")).map(|r| r.id));
        let st = self.st();
        let soon = |id: &i64| st.last_wake.get(id).is_some_and(|t| t.elapsed() < WOKEN_FOR);
        let woken = match one {
            Some(id) => soon(&id),
            None => st.last_wake.keys().any(soon),
        };
        let pairing = st.pairs.iter().any(|(id, p)| one.is_none_or(|o| o == *id) && p.state == "waiting");
        Some(if woken || pairing { REFRESH_SOON_SEC } else { REFRESH_SEC })
    }

    /// The rows of a source, for this person.
    pub async fn rows(self: &Arc<Self>, who: &Who, set: &Settings, h: &Hosts, source: &str, req: &SourceRequest) -> Vec<Row> {
        if !who.allowed() {
            return Vec::new();
        }
        match source {
            RIGS => {
                let mut rows = self.rig_list_rows(who, h).await;
                if rows.is_empty() && who.admin {
                    let mut add = row("add", "No game PCs here yet", "Add a gaming PC and its games become a library.", "devices");
                    add.insert("trailing".into(), json!("Add a PC"));
                    add.insert("route".into(), json!("/page/wittyrigs-add"));
                    rows.push(add);
                }
                rows
            }
            RIG => {
                let Some(rig) = self.rig_of(who, h, req).await else { return Vec::new() };
                match param(req, "part").as_str() {
                    "games" => self.game_rows(h, &rig, &param(req, "mode"), set, Order::of(req)).await,
                    "apps" if who.admin => app_rows(&rig),
                    "apps" => Vec::new(),
                    _ => self.action_rows(who, &rig).await,
                }
            }
            FOUND if who.admin => self.found_rows(who).await,
            LOCAL if who.admin => self.local_rows(who, h).await,
            PLAY => self.play_rows(who, set, h, req).await,
            GAME => self.game_head(who, set, h, req).await,
            ADD_FORM if who.admin => add_form(),
            EDIT_FORM if who.admin => match self.rig_of(who, h, req).await {
                Some(rig) => self.edit_form(who, &rig).await,
                None => Vec::new(),
            },
            DEVICE_FORM if who.admin => match self.rig_of(who, h, req).await {
                Some(rig) => device_form(&rig),
                None => Vec::new(),
            },
            _ => Vec::new(),
        }
    }

    /// The PC a request is about, when this person may see it: by its number (`rig`), its library
    /// (`library`) or one of its games (`game`).
    async fn rig_of(&self, who: &Who, h: &Hosts, req: &SourceRequest) -> Option<Rig> {
        let game = param(req, "game");
        let rig = match (param(req, "rig").parse::<i64>(), param(req, "library")) {
            (Ok(id), _) => self.store.get(id),
            (_, lib) if !lib.is_empty() => self.store.by_library(&lib),
            _ if !game.is_empty() => library::game_of(&h.me, &self.store, &game).await.ok().map(|g| g.0),
            _ => None,
        }?;
        self.visible(who, h, &rig).await.then_some(rig)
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

    /// The PCs on this network as far as they are known, and whether it is still looking. The search goes on by
    /// itself, so no page waits for it.
    async fn look(self: &Arc<Self>, who: &Who) -> (Vec<FoundView>, bool) {
        let known: Vec<i64> = self.store.rigs().iter().map(|r| r.id).collect();
        let due = {
            let mut st = self.st();
            // What was found before a PC was added or removed says the wrong thing about it.
            if st.looked.as_ref().is_some_and(|(_, had, _)| *had != known) {
                st.looked = None;
            }
            let due = !st.looking && st.looked.as_ref().is_none_or(|(at, ..)| at.elapsed() >= LOOK_LIFE);
            st.looking |= due;
            due
        };
        if due {
            let (app, who) = (self.clone(), who.clone());
            let search = tokio::spawn(async move {
                let list = app.find(&who).await;
                let mut st = app.st();
                st.looking = false;
                if let Ok(list) = list {
                    st.looked = Some((Instant::now(), known, list));
                }
            });
            drop(tokio::time::timeout(PAGE_WAIT, search).await);
        }
        let st = self.st();
        (st.looked.as_ref().map_or_else(Vec::new, |(.., l)| l.clone()), st.looking)
    }

    async fn found_rows(self: &Arc<Self>, who: &Who) -> Vec<Row> {
        let (list, looking) = self.look(who).await;
        if looking && list.iter().all(|f| f.added) {
            return vec![row("looking", "Looking on your network", "Gaming PCs that answer appear here.", "search")];
        }
        list.iter()
            .filter(|f| !f.added)
            .map(|f| {
                let addr = if f.port != 0 && f.port != DEFAULT_PORT { format!("{}:{}", f.address, f.port) } else { f.address.clone() };
                let mut r = trailing(row(&format!("found-{addr}"), &f.name, &format!("Version {}", f.version), "plus"), "Add");
                r.insert("action".into(), json!({ "type": "command", "op": CMD_ADD, "item": addr, "params": { "address": addr } }));
                r
            })
            .collect()
    }

    async fn local_rows(&self, who: &Who, h: &Hosts) -> Vec<Row> {
        let Ok(st) = self.local_state(who, h).await else { return Vec::new() };
        let op = if st.enabled { CMD_LOCAL_OFF } else { CMD_LOCAL_ON };
        let mut switch = row("enabled", "Offer this server's games", "They get a library, and play like any game PC's.", "settings");
        switch.insert("control".into(), json!({ "type": "switch", "value": st.enabled }));
        let mut act = json!({ "type": "command", "op": op, "item": "local", "params": {} });
        if !st.enabled {
            act["confirm"] = json!(format!(
                "Sunshine is a separate program under the {} license, and WittyRigs doesn't include it. Offer this server's games?",
                st.license
            ));
        }
        switch.insert("action".into(), act);
        let installed = if st.installed.is_empty() {
            "Not found on this server. Install it first.".to_owned()
        } else {
            "Installed on this server.".to_owned()
        };
        let mut licence = row(
            "licence",
            "Get Sunshine",
            &format!("From its own project. It is free ({}), and not part of WittyRigs.", st.license),
            "info",
        );
        licence.insert("action".into(), json!({ "type": "external", "url": st.source }));
        let mut out = vec![switch, row("installed", "Sunshine", &installed, "info"), licence];
        if st.enabled {
            let running = if st.running { "Running." } else { "Not running. Start Sunshine on this server." };
            out.push(row("running", "Sharing games now", running, "info"));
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
        let link = |id: &str, title: &str, sub: &str, icon: &str, page: &str| {
            let mut r = row(id, title, sub, icon);
            r.insert("route".into(), json!(format!("/page/{page}?item={}&name={}", rig.id, escape(&rig.name))));
            r
        };
        out.push(link(
            "edit",
            "Name and addresses",
            "What it's called here, where it is, and where from away from home.",
            "settings",
            PAGE_EDIT,
        ));
        if v.paired {
            out.push(link(
                "device",
                "Pair a streaming app",
                "Types the PIN a streaming app shows into the host on that PC.",
                "plug",
                PAGE_DEVICE,
            ));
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
            let sub = if p.state == "failed" && !p.message.is_empty() {
                p.message
            } else {
                "Shows a PIN to type into Sunshine on that PC.".into()
            };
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

    /// Every PC game this person may see, for another module to show beside its own (the shared feature
    /// `games.sharedpcs`): what each is called, where it plays and how that PC is, and the page that plays it.
    pub async fn shared_games(&self, who: &Who, set: &Settings, h: &Hosts) -> Value {
        let (mut games, mut pcs) = (Vec::new(), 0);
        for rig in self.store.rigs() {
            if !who.allowed() || !self.visible(who, h, &rig).await {
                continue;
            }
            pcs += 1;
            let v = self.view_of(who, &rig).await;
            let q = ListItemsParams { library: Some(rig.library.clone()), limit: Some(500), ..ListItemsParams::default() };
            let Ok(page) = h.me.list_items(&q).await else { continue };
            for it in page.items.iter().filter(|it| it.kind == library::GAME) {
                let playable = set.media_port.is_some();
                let mut g = json!({
                    "id": it.id, "title": it.title, "pc": rig.name, "state": state_label(&v.state),
                    "running": v.current_game.as_deref() == Some(it.title.as_str()),
                    "page": if playable { PAGE_PLAY } else { "wittyrigs-game" },
                    "params": { "item": it.id, "name": it.title },
                });
                if picture(it).is_some() {
                    g["cover"] = json!(it.id);
                }
                games.push(g);
            }
        }
        json!({ "games": games, "pcs": pcs })
    }

    /// A PC's games this person may see, by title: each opens the player, or starts the game on the PC.
    async fn game_rows(&self, h: &Hosts, rig: &Rig, mode: &str, set: &Settings, order: Order) -> Vec<Row> {
        let q = ListItemsParams { library: Some(rig.library.clone()), limit: Some(500), ..ListItemsParams::default() };
        let Ok(page) = h.me.list_items(&q).await else { return Vec::new() };
        let mut items = page.items;
        items.sort_by_cached_key(|it| it.title.to_lowercase());
        if order.by_added {
            items.sort_by_key(|it| it.added);
        }
        if order.desc {
            items.reverse();
        }
        items
            .iter()
            .map(|it| {
                let mut r = row(&it.id, &it.title, &format!("Plays on {}", rig.name), "game");
                r.insert("kind".into(), json!("game"));
                if let Some(p) = picture(it) {
                    r.insert("images".into(), json!({ "poster": p }));
                }
                if mode == "play" && set.media_port.is_some() {
                    r.insert("route".into(), json!(format!("/page/{PAGE_PLAY}?item={}&name={}", it.id, escape(&it.title))));
                    r
                } else {
                    r.insert("badges".into(), json!(["On the PC"]));
                    command(r, CMD_START, &it.id, "", &[])
                }
            })
            .collect()
    }

    /// The top of a game's page: its cover, its name, where it plays and how that PC is, opening
    /// the player.
    async fn game_head(&self, who: &Who, set: &Settings, h: &Hosts, req: &SourceRequest) -> Vec<Row> {
        let Ok((rig, _, title)) = self.game(who, h, &param(req, "item")).await else { return Vec::new() };
        let item = param(req, "item");
        let v = self.view_of(who, &rig).await;
        let mut r = row(&item, &title, &format!("Plays on {}", rig.name), "game");
        r.insert("kind".into(), json!("game"));
        r.insert("overview".into(), json!(format!("{}: {}", state_label(&v.state), line(&v))));
        if set.media_port.is_some() {
            r.insert("route".into(), json!(format!("/page/{PAGE_PLAY}?item={item}&name={}", escape(&title))));
        }
        if let Ok(it) = h.me.get_item(&item, &witty::host::GetItemParams::default()).await
            && let Some(p) = picture(&it)
        {
            r.insert("images".into(), json!({ "poster": p, "backdrop": p }));
        }
        vec![r]
    }

    async fn edit_form(&self, who: &Who, rig: &Rig) -> Vec<Row> {
        let v = self.view_of(who, rig).await;
        let mut out = vec![
            field("name", "Name", "What it's called here, and its library.", "settings", &rig.name),
            field(
                "remoteAddress",
                "Address away from home",
                "Where a streaming app reaches it from outside your network, such as a VPN address. Left empty, there is none.",
                "globe",
                v.remote_address.as_deref().unwrap_or(""),
            ),
            field(
                "mac",
                "Hardware address",
                "Only to type in when it can't tell this server itself, such as aa:bb:cc:dd:ee:ff. Left empty, it stays as it is.",
                "plug",
                "",
            ),
        ];
        if !rig.is_local() {
            out.insert(
                1,
                field(
                    "address",
                    "Address",
                    "Where this server finds it: a name or number, and a port only when it isn't the usual one.",
                    "devices",
                    &v.address.unwrap_or_default(),
                ),
            );
            out.push(switch(
                "confirmPublic",
                "It's on the internet",
                "Needed to save an address on the internet, which opens the PC's streaming ports to everyone. A VPN is much safer.",
                "warning",
            ));
        }
        out
    }

    /// The ways to play one game, for a kind of app. `mode`: `page` and `device` are a computer and a phone or
    /// television that draw the player, `computer` and `client` the same two where it isn't drawn.
    async fn play_rows(&self, who: &Who, set: &Settings, h: &Hosts, req: &SourceRequest) -> Vec<Row> {
        let item = param(req, "item");
        let (mode, os) = (param(req, "mode"), param(req, "os"));
        let (here, computer) = (matches!(mode.as_str(), "page" | "device"), matches!(mode.as_str(), "page" | "computer"));
        let dev = Device { client: if computer { "browser".into() } else { "android".into() }, os: os.clone() };
        let Ok(v) = self.play_plan(who, set, h, &item, dev).await else { return Vec::new() };
        let mut out = Vec::new();
        if !v.ready {
            out.push(row("state", "Not ready", &v.message, "warning"));
        }
        if here && v.methods.iter().any(|m| m.kind == "client") {
            let mut r = row("play", "Play here", "Plays in this page, with a controller, keyboard, mouse or touch.", "play");
            r.insert("route".into(), json!(format!("/page/{PAGE_PLAY}?item={}&name={}", item, escape(&v.game.title))));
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
        out.extend(self.moonlight_rows(who, set, h, &item, computer, &v).await);
        // An Android phone or TV opens the app itself; a page drawn anywhere else leaves this row out.
        let mut r = row("open", "Open Moonlight", "Then choose the PC and the game.", "play");
        let store = ways::install_for(if os == "firetv" { "firetv" } else { "android" }).map(|i| i.url);
        r.insert("action".into(), json!({ "type": "launch", "url": store, "params": { "android": { "package": ways::ANDROID_PACKAGE } } }));
        out.push(r);
        let install = ways::install_for(&os).or_else(|| ways::install_for("windows"));
        if let Some(i) = install {
            let name = if os.is_empty() { "Get Moonlight".to_owned() } else { format!("Get {}", i.name) };
            let mut r = row("get", &name, &format!("{} ({})", i.note_or("A free program"), i.license), "download");
            r.insert("action".into(), json!({ "type": "external", "url": i.url }));
            out.push(r);
        }
        // Last: how the PC is.
        out.push(trailing(row("pc", &v.rig.name, &line(&v.rig), "devices"), state_label(&v.rig.state)));
        out
    }

    /// Playing through Moonlight by hand: the line to paste (a computer's page), the steps, and the
    /// first-time setup.
    async fn moonlight_rows(&self, who: &Who, set: &Settings, h: &Hosts, item: &str, computer: bool, v: &PlayView) -> Vec<Row> {
        let Ok((rig, app, title)) = self.game(who, h, item).await else { return Vec::new() };
        let address = streams::address_for(&rig, set.away);
        let mut out = Vec::new();
        if set.away && address.is_empty() {
            return out;
        }
        if computer && !address.is_empty() {
            let t = Target {
                rig_name: rig.name.clone(),
                address: address.clone(),
                port: rig.port,
                uuid: rig.uuid.clone(),
                app_id: app,
                app_name: title.clone(),
                away: set.away,
            };
            if let Some(args) = ways::moonlight_args(&t) {
                for (os, name) in [("windows", "Windows"), ("mac", "Mac"), ("linux", "Linux")] {
                    let text = ways::command_line(os, &args);
                    let mut r = row(&format!("copy-{os}"), &format!("Copy the Moonlight command ({name})"), &text, "game");
                    r.insert("action".into(), json!({ "type": "copy", "params": { "text": text } }));
                    out.push(r);
                }
            }
        }
        out.push(row(
            "steps",
            "Open it in Moonlight yourself",
            &format!("Open the Moonlight app, choose {}, then choose {title}.", rig.name),
            "info",
        ));
        let setup = if address.is_empty() {
            vec![format!(
                "Open Moonlight, choose {}, and type the PIN it shows in Sunshine on that PC, or ask whoever runs this server.",
                v.rig.name
            )]
        } else {
            ways::setup_steps(&rig.name, &address, rig.port)
        };
        for (n, step) in setup.iter().enumerate() {
            let title = if setup.len() == 1 { "First time".to_owned() } else { format!("First time, step {}", n + 1) };
            out.push(row(&format!("setup-{}", n + 1), &title, step, "info"));
        }
        out
    }
}

/// The order the page's filter bar asks for: by name from A unless it says otherwise.
#[derive(Debug, Clone, Copy, Default)]
struct Order {
    by_added: bool,
    desc: bool,
}

impl Order {
    fn of(req: &SourceRequest) -> Self {
        let filter = |name: &str| req.params.get("filter").and_then(|f| f.get(name)).and_then(Value::as_str).unwrap_or_default();
        Self { by_added: filter("sort") == "added", desc: matches!(filter("desc"), "1" | "true") }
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

/// A row with a text field.
fn field(name: &str, title: &str, sub: &str, icon: &str, value: &str) -> Row {
    let mut r = row(name, title, sub, icon);
    r.insert("control".into(), json!({ "type": "field", "name": name, "value": value }));
    r
}

/// A row with a switch, off.
fn switch(name: &str, title: &str, sub: &str, icon: &str) -> Row {
    let mut r = row(name, title, sub, icon);
    r.insert("control".into(), json!({ "type": "switch", "name": name, "value": false }));
    r
}

/// What adds a PC by its address.
fn add_form() -> Vec<Row> {
    vec![
        field("address", "Address", "Its name or number on your network, such as 192.168.1.20.", "devices", ""),
        field("name", "Name", "Leave it empty to use the PC's own name.", "settings", ""),
        switch("confirmPublic", "Add it anyway if it's on the internet", "That opens the PC to everyone. A VPN is much safer.", "warning"),
    ]
}

/// What pairs a streaming app with a PC, through Sunshine's own page there.
fn device_form(rig: &Rig) -> Vec<Row> {
    let mut password = field("password", "Sunshine password", &format!("The one for Sunshine on {}.", rig.name), "user", "");
    if let Some(c) = password.get_mut("control").and_then(Value::as_object_mut) {
        c.insert("secret".into(), json!(true));
    }
    vec![
        field("pin", "PIN", "The four digits the streaming app shows.", "info", ""),
        field("device", "Name of the app's device", "Such as Living room TV. Left empty, the PC names it.", "settings", ""),
        field("username", "Sunshine user name", "", "user", ""),
        password,
    ]
}

/// A card's art: the item's poster at the server's picture route, with no size (the renderer adds
/// one). An item with no poster has no art.
fn picture(item: &witty::host::Item) -> Option<String> {
    let id = item.pictures.as_ref()?.poster.as_deref()?;
    (!id.is_empty() && id.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')).then(|| format!("/api/v2/pictures/{id}"))
}
