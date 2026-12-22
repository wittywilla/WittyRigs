// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors

//! Finding, adding, changing, pairing, waking and removing game PCs, and who may see them.

use crate::{
    app::{App, Pairing, WAKE_EVERY, state_for},
    fail::{Fail, Res},
    library::{self, Hosts},
    settings::Who,
    store::{Rig, now},
};
use futures_util::{StreamExt, future::join_all, stream};
use serde::Serialize;
use serde_json::{Value, json};
use std::{sync::Arc, time::Duration};
use wittycouch_gamestream::{
    CancelToken, Client, DEFAULT_PORT, Error, MAX_FOUND, Policy, Reach, cert_fingerprint, check_address, clean_address, discover, new_pin,
    parse_mac,
};

/// A PC as the API shows it. Where it is and how it is identified are for administrators.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct RigView {
    /// Its number.
    pub id: i64,
    /// The library that holds its games.
    pub library_id: String,
    /// Its name.
    pub name: String,
    /// It has been paired.
    pub paired: bool,
    /// online, busy, asleep, no-sunshine, not-paired, cert-changed or error.
    pub state: String,
    /// What that means.
    pub message: String,
    /// The game that is running.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub current_game: Option<String>,
    /// It can be woken from here.
    pub can_wake: bool,
    /// This person may end what is running.
    pub can_quit: bool,
    /// Administrators: where it is.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub address: Option<String>,
    /// Administrators: its base port, when it isn't the usual one.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub port: Option<u16>,
    /// Administrators: where a streaming app reaches it from away from home.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub remote_address: Option<String>,
    /// Administrators: its server's version.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub version: Option<String>,
    /// Administrators: the fingerprint of the certificate it was paired with.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub fingerprint: Option<String>,
    /// Administrators: it has told this server how to wake it.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub has_mac: Option<bool>,
    /// Administrators: it is over the internet.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub public: Option<bool>,
    /// Administrators: its web interface.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub web_url: Option<String>,
}

/// A PC that answered on the network.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct FoundView {
    /// Its name.
    pub name: String,
    /// Its address.
    pub address: String,
    /// Its base port.
    pub port: u16,
    /// Its server's version.
    pub version: String,
    /// It has been added.
    pub added: bool,
}

/// What an administrator may change of a PC; what is left out stays.
#[derive(Debug, Default, Clone)]
pub struct Update {
    /// A new name.
    pub name: Option<String>,
    /// A new address.
    pub address: Option<String>,
    /// Where it is reached from away from home; blank clears.
    pub remote_address: Option<String>,
    /// Its hardware address; blank clears.
    pub mac: Option<String>,
    /// An address on the internet is wanted.
    pub confirm_public: bool,
}

const PUBLIC_ADDED: &str = "That address is on the internet, which means this PC's game streaming ports are open to everyone. A VPN is much safer: see the guide. Add it anyway only if you know that's what you want.";
const PUBLIC_CHANGED: &str = "That address is on the internet. A VPN is much safer: see the guide.";

/// What anyone but an administrator is told of a PC that needs sorting out.
const ASK: &str = "Something needs sorting out on this PC. Ask whoever runs this server.";

/// Only an administrator may.
pub fn admin(who: &Who) -> Res<()> {
    if who.admin { Ok(()) } else { Err(Fail::new(403, "Only an administrator can do that.")) }
}

fn connect_message(err: &Error) -> (u16, String) {
    match err {
        Error::Refused => (502, "That PC is on, but Sunshine isn't running on it. Install or start Sunshine, then try again.".into()),
        Error::BadAnswer => (502, "Something answered at that address, but it isn't a game-streaming host.".into()),
        Error::Blocked(_) => (400, "That address isn't allowed here.".into()),
        _ => (
            502,
            "That PC didn't answer. Check the address, that it's on, and that its game-streaming host is installed and running.".into(),
        ),
    }
}

/// Why pairing didn't finish, in words for a person.
pub fn pair_message(e: &Error) -> String {
    match e {
        Error::Cancelled => "Pairing was cancelled.".into(),
        Error::WrongPin | Error::PairTimedOut | Error::AlreadyPairing | Error::Imposter | Error::TooOld => format!("{e}."),
        _ => format!("Pairing didn't finish: {e}."),
    }
}

/// A name or address that checked out, and what kind of place it is.
struct Checked {
    host: String,
    port: u16,
    reach: Reach,
}

async fn check(address: &str) -> Res<Checked> {
    let (host, port) = clean_address(address).map_err(|e| Fail::new(400, e.to_string()))?;
    let reach = check_address(&host).await.map_err(|_| {
        Fail::new(400, "That address can't be a computer on your network, or its name couldn't be found. Try its IP address.")
    })?;
    Ok(Checked { host, port, reach })
}

fn tracing_note(what: &str, who: &Who) {
    eprintln!("wittyrigs: {what} (account {})", who.id);
}

impl App {
    /// A PC this person may see, as they may: an administrator's every one, anyone else's those
    /// with a game they may see. Anything else is "not found", as if it isn't there.
    pub async fn rig_for(&self, who: &Who, h: &Hosts, id: &str) -> Res<Rig> {
        let id: i64 = id.parse().ok().filter(|n| *n > 0).ok_or_else(|| Fail::new(400, "bad id"))?;
        let rig = self.store.get(id).ok_or_else(|| Fail::new(404, "not found"))?;
        if who.id.is_empty() || !self.visible(who, h, &rig).await {
            return Err(Fail::new(404, "not found"));
        }
        Ok(rig)
    }

    /// Whether a person may see a PC: an administrator always, anyone else when they can see a game of it.
    pub async fn visible(&self, who: &Who, h: &Hosts, rig: &Rig) -> bool {
        !who.id.is_empty() && (who.admin || library::can_see(&h.me, &rig.library).await)
    }

    /// A PC as this person is told of it.
    pub async fn view_of(&self, who: &Who, rig: &Rig) -> RigView {
        let st = self.status(rig).await;
        // The hardware address may just have been learned.
        let rig = self.store.get(rig.id).unwrap_or_else(|| rig.clone());
        let can_quit = st.state == "busy" && (who.admin || self.started_by(rig.id, &who.id, st.current_app));
        let mut v = RigView {
            id: rig.id,
            library_id: rig.library.clone(),
            name: rig.name.clone(),
            paired: !rig.cert.is_empty(),
            state: st.state.clone(),
            message: st.message.clone(),
            current_game: st.current_game.clone(),
            can_wake: !rig.mac.is_empty() && st.state == "asleep",
            can_quit,
            address: None,
            port: None,
            remote_address: None,
            version: None,
            fingerprint: None,
            has_mac: None,
            public: None,
            web_url: None,
        };
        if !who.admin {
            if matches!(st.state.as_str(), "cert-changed" | "not-paired" | "error") {
                v.message = ASK.into();
            }
            return v;
        }
        v.address = Some(rig.address.clone());
        v.port = (rig.port != 0).then_some(rig.port);
        v.remote_address = Some(rig.remote_address.clone()).filter(|a| !a.is_empty());
        v.version = Some(st.version.clone()).filter(|a| !a.is_empty());
        v.has_mac = Some(!rig.mac.is_empty());
        v.public = Some(rig.public);
        if !rig.cert.is_empty() {
            v.fingerprint = Some(cert_fingerprint(rig.cert.as_bytes()));
        }
        if let Ok(c) = self.client(&rig, false).await {
            v.web_url = Some(c.web_url());
        }
        v
    }

    /// The PCs this person can see, and how they are; the ones seen on are read again now and then.
    pub async fn rigs(self: &Arc<Self>, who: &Who, h: &Hosts) -> Vec<RigView> {
        if !who.allowed() {
            return Vec::new();
        }
        let all = self.store.rigs();
        let views = join_all(all.iter().map(|rig| async move {
            if !self.visible(who, h, rig).await {
                return None;
            }
            let v = self.view_of(who, rig).await;
            if v.paired && matches!(v.state.as_str(), "online" | "busy") {
                self.sync_soon(&h.module, rig);
            }
            Some(v)
        }))
        .await;
        views.into_iter().flatten().collect()
    }

    /// Looks for PCs on this server's network that answer as game-stream servers (an administrator).
    pub async fn find(&self, who: &Who) -> Res<Vec<FoundView>> {
        admin(who)?;
        {
            let mut st = self.st();
            if st.finding {
                return Err(Fail::new(409, "Already looking. Try again in a moment."));
            }
            st.finding = true;
        }
        let found = match &self.tuning.found {
            Some(f) => f.clone(),
            None => discover(Duration::from_secs(3), MAX_FOUND).await,
        };
        let known = self.store.rigs();
        let out: Vec<Option<(FoundView, Option<Rig>)>> = stream::iter(found)
            .map(|f| {
                let known = &known;
                async move {
                    // The network can say anything, so it only counts if the PC itself answers.
                    let c = Client::new(f.address.clone()).with_port(f.port);
                    let info = c.hello().await.ok()?;
                    let rig = known.iter().find(|r| !r.uuid.is_empty() && r.uuid.eq_ignore_ascii_case(&info.uuid)).cloned();
                    Some((
                        FoundView { name: info.name, address: f.address, port: f.port, version: info.version, added: rig.is_some() },
                        rig,
                    ))
                }
            })
            .buffer_unordered(8)
            .collect()
            .await;
        self.st().finding = false;
        let mut views = Vec::new();
        for (v, rig) in out.into_iter().flatten() {
            if let Some(rig) = rig {
                self.rig_moved(&rig, &v).await;
            }
            views.push(v);
        }
        Ok(views)
    }

    /// Follows a paired PC to a new address, when its router gave it another. A name on the
    /// network proves nothing: only answering with the pinned certificate does.
    async fn rig_moved(&self, rig: &Rig, f: &FoundView) {
        if rig.cert.is_empty() || (rig.address == f.address && (rig.port == f.port || rig.port == 0)) {
            return;
        }
        let Ok(id) = self.identity().await else { return };
        let there = Client::new(f.address.clone())
            .with_port(f.port)
            .with_identity(id)
            .with_pinned_cert(rig.cert.clone().into_bytes())
            .with_policy(Self::policy(rig));
        if there.status().await.is_err() {
            return;
        }
        let (address, port) = (f.address.clone(), if f.port == DEFAULT_PORT { 0 } else { f.port });
        if self.store.edit(rig.id, |r| (r.address, r.port) = (address, port)).is_ok() {
            self.forget_status(rig.id);
            eprintln!("wittyrigs: a PC moved to a new address");
        }
    }

    /// Adds a PC: it has to answer as a game-streaming host. Its library is made on the server.
    pub async fn add(&self, who: &Who, h: &Hosts, address: &str, name: &str, confirm_public: bool) -> Res<RigView> {
        admin(who)?;
        let c = check(address).await?;
        if c.reach == Reach::Public && !confirm_public {
            return Err(Fail::new(409, PUBLIC_ADDED).with_flag("public"));
        }
        let public = c.reach == Reach::Public;
        let probe = Client::new(c.host.clone()).with_port(c.port).with_policy(Policy { allow_public: public, ..Policy::default() });
        let info = probe.hello().await.map_err(|e| {
            let (code, msg) = connect_message(&e);
            Fail::new(code, msg)
        })?;
        if let Some(other) = self.store.rigs().iter().find(|r| r.uuid.eq_ignore_ascii_case(&info.uuid)) {
            return Err(Fail::new(409, format!("That PC has already been added, as {}.", other.name)));
        }
        let mut name = name.trim().to_owned();
        if name.is_empty() {
            name = info.name.clone();
        }
        if name.is_empty() {
            name = "Gaming PC".into();
        }
        let name: String = name.chars().take(100).collect();
        let library = library::create(&h.module, &name).await?;
        let rig = Rig {
            id: 0,
            library: library.clone(),
            name,
            address: c.host,
            port: c.port,
            remote_address: String::new(),
            public,
            uuid: info.uuid,
            mac: String::new(),
            cert: String::new(),
            paired_at: 0,
            created_at: 0,
            apps: Vec::new(),
            local: false,
        };
        let rig = match self.store.insert(rig) {
            Ok(r) => r,
            Err(e) => {
                let _ = library::delete(&h.module, &library).await;
                return Err(Fail::new(500, e.to_string()));
            }
        };
        tracing_note("a PC was added", who);
        Ok(self.view_of(who, &rig).await)
    }

    /// Changes a PC's name, address, away-from-home address or wake address. A new address keeps
    /// the pinned certificate, so it must still be the same PC there.
    pub async fn update(&self, who: &Who, h: &Hosts, id: &str, u: Update) -> Res<RigView> {
        admin(who)?;
        let mut rig = self.rig_for(who, h, id).await?;
        let mut renamed = false;
        if let Some(name) = &u.name {
            let name = name.trim();
            if name.is_empty() || name.chars().count() > 100 {
                return Err(Fail::new(400, "A name is required, up to 100 characters."));
            }
            library::rename(&h.module, &rig.library, name).await?;
            rig.name = name.into();
            renamed = true;
        }
        if let Some(address) = &u.address {
            let c = check(address).await?;
            if c.reach == Reach::Public && !u.confirm_public {
                return Err(Fail::new(409, PUBLIC_CHANGED).with_flag("public"));
            }
            (rig.address, rig.port, rig.public) = (c.host, c.port, c.reach == Reach::Public);
        }
        if let Some(remote) = &u.remote_address {
            rig.remote_address.clear();
            if !remote.trim().is_empty() {
                let (host, _) = clean_address(remote).map_err(|e| Fail::new(400, e.to_string()))?;
                rig.remote_address = host;
            }
        }
        if let Some(mac) = &u.mac {
            rig.mac.clear();
            if !mac.trim().is_empty() {
                let hw = parse_mac(mac).map_err(|e| Fail::new(400, e.to_string()))?;
                rig.mac = hw.iter().map(|b| format!("{b:02x}")).collect::<Vec<_>>().join(":");
            }
        }
        let kept = rig.clone();
        let rig = self
            .store
            .edit(rig.id, |r| {
                (r.name, r.address, r.port, r.public, r.remote_address, r.mac) =
                    (kept.name, kept.address, kept.port, kept.public, kept.remote_address, kept.mac);
            })
            .map_err(|e| Fail::new(500, e.to_string()))?
            .ok_or_else(|| Fail::new(404, "not found"))?;
        self.forget_status(rig.id);
        if renamed {
            // Every game's tag names the PC.
            let _ = self.republish(&h.module, rig.id).await;
        }
        Ok(self.view_of(who, &rig).await)
    }

    /// Forgets a PC and its rows, and with `library`, the library the server keeps for it.
    pub async fn remove_rig(&self, h: &Hosts, rig: &Rig, library: bool) -> Res<()> {
        self.forget_rig(rig.id);
        if library {
            library::delete(&h.module, &rig.library).await?;
        }
        self.store.remove(rig.id).map_err(|e| Fail::new(500, e.to_string()))?;
        Ok(())
    }

    /// Forgets a PC, its library and its games. The PC keeps this server on its own list until
    /// someone removes it there, which the protocol leaves no way to do.
    pub async fn remove(&self, who: &Who, h: &Hosts, id: &str) -> Res<Value> {
        admin(who)?;
        let rig = self.rig_for(who, h, id).await?;
        self.remove_rig(h, &rig, true).await?;
        tracing_note("a PC was removed", who);
        Ok(
            json!({ "ok": true, "note": format!("To finish, remove {} from the paired devices in Sunshine on that PC.", wittycouch_gamestream::DEVICE_NAME) }),
        )
    }

    /// A library was deleted on the server (its settings), in case it's a PC's: the PC goes with it.
    pub async fn library_gone(&self, library: &str) {
        if let Some(rig) = self.store.by_library(library) {
            self.forget_rig(rig.id);
            let _ = self.store.remove(rig.id);
        }
    }

    /// Takes away the PCs whose library the server no longer has: one removed while this wasn't
    /// running. An empty answer could be anything, so it changes nothing.
    pub async fn reconcile(&self, host: &witty::HostClient) {
        let Ok(libs) = host.list_libraries().await else { return };
        if libs.libraries.is_empty() {
            return;
        }
        for rig in self.store.rigs() {
            if !libs.libraries.iter().any(|l| l.id == rig.library) {
                self.library_gone(&rig.library).await;
            }
        }
    }

    /// How pairing a PC is going; state `none` when nothing has been started.
    pub fn pairing_of(&self, rig: i64) -> Pairing {
        self.st().pairs.get(&rig).cloned().unwrap_or(Pairing {
            pin: String::new(),
            state: "none".into(),
            message: String::new(),
            kind: String::new(),
            cancel: None,
        })
    }

    fn finish_pair(&self, rig: i64, state: &str, message: &str) {
        if let Some(p) = self.st().pairs.get_mut(&rig) {
            p.state = state.into();
            p.message = message.into();
            p.pin.clear();
            p.cancel = None;
        }
    }

    /// Starts pairing, or answers with the pairing already waiting. The answer has the PIN to type
    /// into Sunshine, and pairing carries on until someone does, or the time runs out.
    pub async fn start_pair(self: &Arc<Self>, who: &Who, h: &Hosts, id: &str) -> Res<Pairing> {
        admin(who)?;
        let rig = self.rig_for(who, h, id).await?;
        let cancel = CancelToken::new();
        let pin = new_pin();
        let p = Pairing {
            pin: pin.clone(),
            state: "waiting".into(),
            message: String::new(),
            kind: "server".into(),
            cancel: Some(cancel.clone()),
        };
        {
            let mut st = self.st();
            if let Some(other) = st.pairs.get(&rig.id).filter(|p| p.state == "waiting") {
                return Ok(other.clone());
            }
            st.pairs.insert(rig.id, p.clone());
        }
        // Whatever was paired before is set aside: a new certificate is what the PIN is for.
        let client = match self.client(&rig, false).await {
            Ok(c) => c,
            Err(f) => {
                self.finish_pair(rig.id, "failed", &f.message);
                return Ok(self.pairing_of(rig.id));
            }
        };
        let (app, host) = (self.clone(), h.module.clone());
        tokio::spawn(async move {
            match client.pair(&pin, &cancel).await {
                Ok(cert) => {
                    let pem = String::from_utf8_lossy(&cert).into_owned();
                    let stored = app.store.edit(rig.id, |r| {
                        r.cert = pem;
                        r.paired_at = now();
                    });
                    if let Err(e) = stored {
                        app.finish_pair(rig.id, "failed", &e.to_string());
                        return;
                    }
                    app.forget_status(rig.id);
                    if let Some(r) = app.store.get(rig.id) {
                        app.status_now(&r).await;
                    }
                    app.finish_pair(rig.id, "paired", "Paired. Its games are being added to your library.");
                    eprintln!("wittyrigs: a PC was paired");
                    if let Err(f) = app.sync_rig(&host, rig.id).await {
                        eprintln!("wittyrigs: reading a PC's games: {}", f.message);
                    }
                }
                Err(e) => {
                    app.finish_pair(rig.id, "failed", &pair_message(&e));
                    eprintln!("wittyrigs: pairing a PC failed");
                }
            }
        });
        tracing_note("pairing started", who);
        Ok(p)
    }

    /// How pairing is going.
    pub async fn pair_status(&self, who: &Who, h: &Hosts, id: &str) -> Res<Pairing> {
        admin(who)?;
        let rig = self.rig_for(who, h, id).await?;
        Ok(self.pairing_of(rig.id))
    }

    /// Stops waiting; a no-op when nothing is.
    pub async fn pair_cancel(&self, who: &Who, h: &Hosts, id: &str) -> Res<Value> {
        admin(who)?;
        let rig = self.rig_for(who, h, id).await?;
        if let Some(c) = self.st().pairs.get(&rig.id).and_then(|p| p.cancel.clone()) {
            c.cancel();
        }
        Ok(json!({ "ok": true }))
    }

    /// Types a PIN into Sunshine for another device. Sunshine's sign-in is passed through once to
    /// the pinned certificate, and is never kept or logged, as it can run any command on that PC.
    pub async fn device_pin(&self, who: &Who, h: &Hosts, id: &str, b: &DevicePin) -> Res<Value> {
        admin(who)?;
        let rig = self.rig_for(who, h, id).await?;
        if rig.cert.is_empty() {
            return Err(Fail::new(409, "Pair this PC with the server first."));
        }
        let client = self.client(&rig, true).await?;
        match client.submit_pin(&b.username, &b.password, &b.pin, &b.device).await {
            Ok(()) => {
                tracing_note("a device was paired with a PC", who);
                Ok(json!({ "ok": true }))
            }
            Err(e) => {
                let code = if matches!(e, Error::NoAnswer | Error::Refused) { 502 } else { 400 };
                Err(Fail::new(code, e.to_string()))
            }
        }
    }

    /// Sends a PC the wake-up signal, for anyone who can see it. It only ever goes to the PC's own
    /// hardware address, and from here it works while someone is away from home too, as this server
    /// is on the PC's network.
    pub async fn wake(&self, who: &Who, h: &Hosts, id: &str) -> Res<Value> {
        let rig = self.rig_for(who, h, id).await?;
        self.send_wake(who, &rig)
    }

    /// Sends a PC the wake-up signal, at most once in ten seconds.
    pub(crate) fn send_wake(&self, who: &Who, rig: &Rig) -> Res<Value> {
        if rig.mac.is_empty() {
            return Err(Fail::new(
                409,
                "This PC hasn't told the server how to wake it yet. Turn it on by hand once while it's paired, then this will work.",
            ));
        }
        {
            let mut st = self.st();
            if st.last_wake.get(&rig.id).is_some_and(|t| t.elapsed() < WAKE_EVERY) {
                return Ok(json!({ "ok": true }));
            }
            st.last_wake.insert(rig.id, std::time::Instant::now());
            st.statuses.remove(&rig.id);
        }
        wittycouch_gamestream::wake(&rig.mac, &rig.address).map_err(|_| Fail::new(500, "The wake-up signal couldn't be sent."))?;
        tracing_note("a PC was woken", who);
        Ok(json!({
            "ok": true,
            "note": "A wake-up signal was sent. A PC usually takes under a minute, if Wake-on-LAN is on in its settings.",
        }))
    }

    /// Ends what is running on a PC: for an administrator, and for whoever started it from here.
    pub async fn quit(&self, who: &Who, h: &Hosts, id: &str) -> Res<Value> {
        let rig = self.rig_for(who, h, id).await?;
        if !who.admin {
            // As it is now: the game they started may have ended, and another may be running.
            let st = self.status_now(&rig).await;
            if !self.started_by(rig.id, &who.id, st.current_app) {
                return Err(Fail::new(403, "Only whoever started it, or an admin, can end what's running on this PC."));
            }
        }
        let client = self.client(&rig, true).await?;
        client.quit().await.map_err(|e| Fail::new(502, state_for(true, Err(e)).message))?;
        {
            let mut st = self.st();
            st.starter.remove(&rig.id);
            st.statuses.remove(&rig.id);
        }
        tracing_note("a PC's game was ended", who);
        Ok(json!({ "ok": true }))
    }
}

/// What typing a PIN for another device takes.
#[derive(Debug, Default, serde::Deserialize)]
pub struct DevicePin {
    /// The four digits the device shows.
    #[serde(default)]
    pub pin: String,
    /// What the device is called, when Sunshine asks for a name.
    #[serde(default)]
    pub device: String,
    /// Sunshine's own user name on that PC.
    #[serde(default)]
    pub username: String,
    /// Sunshine's own password, which is never kept.
    #[serde(default)]
    pub password: String,
}
