// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors

//! What the routes work on: the PCs and the module's key (in its data folder), and what is in
//! memory: how each PC is, pairings, what was read when, who started what, and the streams.
//!
//! This makes the server connect where an administrator says, which needs care: connections only
//! speak this one protocol, on its own ports, to fixed paths; answers are parsed into a few fields
//! and nothing a far end says is passed back raw; and nothing here tells anyone but an
//! administrator where a PC is or how it is identified.

use crate::{
    fail::{Fail, Res},
    rigs::FoundView,
    store::{Rig, Store},
};
use serde::Serialize;
use std::{
    collections::{HashMap, HashSet},
    path::PathBuf,
    sync::{
        Arc, Mutex, MutexGuard,
        atomic::{AtomicBool, Ordering},
    },
    time::{Duration, Instant},
};
use witty::{host::LibraryRemoved, module::Event};
use wittycouch::{
    relay::{Launcher, Session, Transports},
    starts::{Starts, Wait},
};
use wittycouch_gamestream::{CancelToken, Client, Error, Found, Identity, Info, Policy, parse_mac};

/// A game's picture from a PC, which has no use for more.
pub const MAX_APP_ART: usize = 2 << 20;
/// How long a PC's state is kept before it is asked again.
pub const STATUS_LIFE: Duration = Duration::from_secs(5);
/// How long after a read of a PC's games they are read again when it is seen.
pub const SYNC_EVERY: Duration = Duration::from_secs(10 * 60);
/// The least time between wake-up signals to one PC.
pub const WAKE_EVERY: Duration = Duration::from_secs(10);
/// Games read from one PC.
pub const MAX_APPS: usize = 500;

/// What tests change; a real server leaves it as it is.
#[derive(Clone)]
pub struct Tuning {
    /// What a search of the network finds, instead of looking.
    pub found: Option<Vec<Found>>,
    /// How long a stream waits with nobody watching.
    pub no_viewer_limit: Duration,
    /// How long the PC has to start streaming.
    pub start_limit: Duration,
    /// Browsers on this machine may connect (a test's does).
    pub loopback_media: bool,
    /// The port this server's own game-streaming host answers on; 0 is the usual one.
    pub local_port: u16,
    /// How often a PC that was woken to play is asked, and how long it is waited for.
    pub wake_wait: Wait,
}

impl Default for Tuning {
    fn default() -> Self {
        Self {
            found: None,
            no_viewer_limit: wittycouch::relay::rtc::NO_VIEWER_LIMIT,
            start_limit: wittycouch::relay::START_LIMIT,
            loopback_media: false,
            local_port: 0,
            wake_wait: Wait::default(),
        }
    }
}

/// How a PC is, in words for people.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct RigState {
    /// online, busy, asleep, no-sunshine, not-paired, cert-changed or error.
    pub state: String,
    /// What it means.
    pub message: String,
    /// The game that is running, by name.
    #[serde(rename = "currentGame", skip_serializing_if = "Option::is_none")]
    pub current_game: Option<String>,
    /// The game that is running, by number.
    #[serde(skip)]
    pub current_app: i64,
    /// The version of its server.
    #[serde(skip)]
    pub version: String,
}

impl RigState {
    fn new(state: &str, message: &str) -> Self {
        Self { state: state.into(), message: message.into(), current_game: None, current_app: 0, version: String::new() }
    }
}

/// How pairing a PC is going.
#[derive(Clone, Serialize)]
pub struct Pairing {
    /// The PIN to type on the PC, while waiting.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub pin: String,
    /// none, waiting, paired or failed.
    pub state: String,
    /// What went wrong, or that it went right.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub message: String,
    /// `server`, or empty when nothing was started.
    pub kind: String,
    #[serde(skip)]
    pub(crate) cancel: Option<CancelToken>,
}

/// One running stream, and whose it is.
pub struct Streaming {
    /// Its id.
    pub id: String,
    /// Whose it is.
    pub user: String,
    /// Which PC.
    pub rig: i64,
    /// Its name.
    pub title: String,
    /// How to reach the PC, to end the game.
    pub client: Client,
    /// The stream itself.
    pub session: Session,
}

#[derive(Default)]
pub(crate) struct State {
    pub statuses: HashMap<i64, (Instant, RigState)>,
    pub pairs: HashMap<i64, Pairing>,
    pub last_sync: HashMap<i64, Instant>,
    pub last_wake: HashMap<i64, Instant>,
    /// Which person last started which game on a PC through this server.
    pub starter: HashMap<i64, (String, i64)>,
    pub syncing: HashMap<i64, Arc<tokio::sync::Mutex<()>>>,
    pub finding: bool,
    /// A page's search of the network is going on.
    pub looking: bool,
    /// What the last one found: when, beside which PCs, and what.
    pub looked: Option<(Instant, Vec<i64>, Vec<FoundView>)>,
    pub starting: HashSet<String>,
    pub sessions: HashMap<String, Arc<Streaming>>,
}

/// The module's state.
pub struct App {
    /// The module's data folder.
    pub dir: PathBuf,
    /// The PCs.
    pub store: Store,
    /// What tests change.
    pub tuning: Tuning,
    /// How a stream is started.
    pub launcher: Launcher,
    /// What each person's start is waiting for.
    pub starts: Arc<Starts>,
    pub(crate) transports: Arc<Transports>,
    ident: tokio::sync::Mutex<Option<Arc<Identity>>>,
    pub(crate) reconciled: AtomicBool,
    pub(crate) state: Mutex<State>,
}

impl App {
    /// A module over a folder and a list of PCs.
    pub fn new(dir: PathBuf, store: Store, launcher: Launcher, tuning: Tuning) -> Arc<App> {
        Arc::new(App {
            dir,
            store,
            tuning,
            launcher,
            starts: Arc::new(Starts::default()),
            transports: Arc::new(Transports::default()),
            ident: tokio::sync::Mutex::new(None),
            reconciled: AtomicBool::new(false),
            state: Mutex::new(State::default()),
        })
    }

    pub(crate) fn st(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(std::sync::PoisonError::into_inner)
    }

    /// Something is going on that nobody is waiting for: a stream, one on its way, or a pairing.
    pub fn busy(&self) -> bool {
        let st = self.st();
        !st.sessions.is_empty() || !st.starting.is_empty() || st.pairs.values().any(|p| p.state == "waiting")
    }

    /// Whether this is the first time it is asked, which is when libraries that went while the
    /// module was not running are looked for.
    pub fn first_use(&self) -> bool {
        !self.reconciled.swap(true, Ordering::SeqCst)
    }

    /// This module's own key and certificate, which every PC pairs with. Making one is an RSA key,
    /// which takes seconds on a small ARM NAS: it is made on its own thread, once.
    pub async fn identity(&self) -> Res<Arc<Identity>> {
        let mut slot = self.ident.lock().await;
        if let Some(i) = &*slot {
            return Ok(i.clone());
        }
        let dir = self.dir.join("identity");
        let made = tokio::task::spawn_blocking(move || Identity::load_or_create(dir)).await;
        let id = match made {
            Ok(Ok(i)) => Arc::new(i),
            _ => return Err(Fail::new(500, "This server's game PC certificate can't be read or made.")),
        };
        *slot = Some(id.clone());
        Ok(id)
    }

    /// Where connections to a PC may go: an administrator chose it, so only the internet needs saying.
    pub fn policy(rig: &Rig) -> Policy {
        Policy { allow_public: rig.public, ..Policy::default() }
    }

    /// A client for a PC, pinned to its certificate once it is paired.
    pub async fn client(&self, rig: &Rig, pinned: bool) -> Res<Client> {
        let id = self.identity().await?;
        let mut c = Client::new(rig.address.clone()).with_port(rig.port).with_identity(id).with_policy(Self::policy(rig));
        if pinned && !rig.cert.is_empty() {
            c = c.with_pinned_cert(rig.cert.clone().into_bytes());
        }
        Ok(c)
    }

    pub(crate) fn forget_status(&self, id: i64) {
        self.st().statuses.remove(&id);
    }

    /// How a PC is, at most every few seconds however many people are looking.
    pub async fn status(&self, rig: &Rig) -> RigState {
        if let Some((at, v)) = self.st().statuses.get(&rig.id)
            && at.elapsed() < STATUS_LIFE
        {
            return v.clone();
        }
        self.status_now(rig).await
    }

    /// How a PC is, asked now.
    pub async fn status_now(&self, rig: &Rig) -> RigState {
        let mut view = match self.client(rig, true).await {
            Err(f) => RigState::new("error", &f.message),
            Ok(client) if rig.cert.is_empty() => state_for(false, client.hello().await),
            Ok(client) => {
                let r = client.status().await;
                // The PC only says its MAC address to someone it trusts, and it's what wakes it.
                if let Ok(info) = &r
                    && info.mac != rig.mac
                    && parse_mac(&info.mac).is_ok()
                {
                    let mac = info.mac.clone();
                    let _ = self.store.edit(rig.id, |r| r.mac = mac);
                }
                state_for(true, r)
            }
        };
        let mut st = self.st();
        if view.state == "online" {
            // Nothing's running, so nothing is anyone's any more: what's started at the PC next isn't theirs.
            st.starter.remove(&rig.id);
        }
        if view.current_app > 0
            && let Some(r) = self.store.get(rig.id)
            && let Some(a) = r.apps.iter().find(|a| a.id == view.current_app)
        {
            view.current_game = Some(a.title.clone());
        }
        st.statuses.insert(rig.id, (Instant::now(), view.clone()));
        view
    }

    /// Whether this person may join what is running: nothing is, it is the game they started, or
    /// they are an administrator and it is that game.
    pub fn may_join(&self, rig: &Rig, st: &RigState, app: i64, user: &str, admin: bool) -> bool {
        if st.current_app == 0 {
            return true;
        }
        if st.current_app != app {
            return false;
        }
        admin || self.started_by(rig.id, user, app)
    }

    /// Whether this person started this game on this PC from here.
    pub fn started_by(&self, rig: i64, user: &str, app: i64) -> bool {
        self.st().starter.get(&rig).is_some_and(|(u, a)| !u.is_empty() && u == user && *a == app)
    }

    /// Ends every stream and pairing: the server is going away. Games on the PCs carry on.
    pub fn stop_all(&self) {
        let (streams, pairs): (Vec<_>, Vec<_>) = {
            let st = self.st();
            (st.sessions.values().cloned().collect(), st.pairs.values().filter_map(|p| p.cancel.clone()).collect())
        };
        for c in pairs {
            c.cancel();
        }
        for s in streams {
            s.session.close();
        }
    }

    /// Drops everything held in memory for a PC.
    pub fn forget_rig(&self, id: i64) {
        let streams: Vec<_> = {
            let mut st = self.st();
            if let Some(c) = st.pairs.remove(&id).and_then(|p| p.cancel) {
                c.cancel();
            }
            st.statuses.remove(&id);
            st.last_sync.remove(&id);
            st.last_wake.remove(&id);
            st.starter.remove(&id);
            st.syncing.remove(&id);
            st.sessions.values().filter(|s| s.rig == id).cloned().collect()
        };
        for s in streams {
            s.session.close();
        }
    }

    /// Ends one person's streams: the account went.
    pub fn end_streams_of(&self, user: &str) {
        let streams: Vec<_> = self.st().sessions.values().filter(|s| s.user == user).cloned().collect();
        for s in streams {
            s.session.close();
        }
    }

    /// The host's `user.deleted` event, which names the account (`user`): its streams end.
    pub fn account_deleted(&self, e: &Event) {
        if let Some(user) = e.data.get("user").and_then(serde_json::Value::as_str).filter(|u| !u.is_empty()) {
            self.end_streams_of(user);
        }
    }

    /// The host's `library.removed` event, which names the library (`library`): the PC that held it goes too.
    pub async fn library_removed(&self, e: Event) {
        if let Ok(r) = serde_json::from_value::<LibraryRemoved>(e.data)
            && !r.library.is_empty()
        {
            self.library_gone(&r.library).await;
        }
    }
}

/// How a PC is, from what it answered.
pub fn state_for(paired: bool, r: Result<Info, Error>) -> RigState {
    let mut s = match r {
        Ok(ref info) if !paired => RigState::new("not-paired", "This PC is on, and needs pairing.").versioned(&info.version),
        Ok(info) if info.current_game > 0 => {
            let mut s = RigState::new("busy", "A game is running on this PC.").versioned(&info.version);
            s.current_app = info.current_game;
            s
        }
        Ok(info) => RigState::new("online", "Ready to play.").versioned(&info.version),
        Err(Error::Refused) => {
            RigState::new("no-sunshine", "This PC is on, but its game-streaming host isn't running. Start it on that PC.")
        }
        Err(Error::NoAnswer) => RigState::new("asleep", "This PC isn't answering. It's asleep, turned off, or not on this network."),
        Err(Error::NotPaired) => RigState::new("not-paired", "This PC no longer trusts this server, so it has to be paired again."),
        Err(Error::CertChanged) => RigState::new(
            "cert-changed",
            "Something other than the PC you paired with answered at that address, so it wasn't trusted. If you reinstalled its game-streaming host, pair it again. If not, check what's at that address.",
        ),
        Err(Error::Blocked(_)) => RigState::new("error", "This PC's address isn't allowed."),
        Err(_) => RigState::new("error", "This PC answered with something that isn't from a game-streaming host."),
    };
    if s.message.is_empty() {
        s.message = "Something is wrong with this PC.".into();
    }
    s
}

impl RigState {
    fn versioned(mut self, v: &str) -> Self {
        self.version = v.into();
        self
    }
}

impl App {
    /// Removes every library this module holds, and what it keeps in its folder (the person asked
    /// for the data to go).
    pub async fn remove_everything(&self, host: &witty::HostClient) {
        for rig in self.store.rigs() {
            if let Err(f) = crate::library::delete(host, &rig.library).await {
                eprintln!("wittyrigs: a library couldn't be removed: {}", f.message);
            }
            self.forget_rig(rig.id);
            let _ = self.store.remove(rig.id);
        }
        let _ = self.store.set_local(false);
        let _ = std::fs::remove_dir_all(self.dir.join("identity"));
        let _ = std::fs::remove_file(self.dir.join(crate::store::FILE));
    }
}
