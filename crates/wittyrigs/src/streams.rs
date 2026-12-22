// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors

//! Playing a game of a PC: what a device can do about it, starting it on the PC to pick up in
//! Moonlight, and streaming it into the browser through the relay (`wittycouch::relay`), which
//! carries the PC's video and sound on over WebRTC and the browser's input back.

use crate::{
    app::{App, Streaming, state_for},
    fail::{Fail, Res},
    library::{self, Hosts},
    rigs::RigView,
    settings::{Settings, Who},
    store::Rig,
    ways::{self, Device, Install, Method, Target},
};
use serde::Serialize;
use serde_json::{Value, json};
use std::{net::IpAddr, sync::Arc, time::Duration};
use wittycouch::{
    play::{Clean, PlayRequest, clean_session_url, resolve_allowed},
    relay::{MediaPlan, Options, Session},
    starts::{Start, Waited},
};
use wittycouch_gamestream::{Error, Reach, StreamOptions, classify};
use wittycouch_host::{Remote, StreamConfig};

/// The most an offer may be.
pub const MAX_OFFER: usize = 256 << 10;
/// The longest an offer may take to answer.
pub const OFFER_TIME: Duration = Duration::from_secs(45);

/// What a device is given to reach a game.
#[derive(Debug, Serialize)]
pub struct PlayView {
    /// The PC.
    pub rig: RigView,
    /// The game.
    pub game: GameView,
    /// The person is away from home.
    pub away: bool,
    /// The PC can start it now.
    pub ready: bool,
    /// This person may play it in the page as things stand: nothing else is running on the PC, or
    /// what is running is theirs to join. A player asks this before it shows itself.
    #[serde(rename = "mayJoin")]
    pub may_join: bool,
    /// Why not, or what to know.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub message: String,
    /// What works, best first.
    pub methods: Vec<Method>,
    /// Where to get Moonlight.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub install: Option<Install>,
    /// How to pair Moonlight with the PC the first time.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub setup: Vec<String>,
}

/// A game, as a device is told of it.
#[derive(Debug, Serialize)]
pub struct GameView {
    /// Its item.
    pub id: String,
    /// Its name.
    pub title: String,
}

/// Why a game didn't start, in words for a person. An administrator is told more.
pub fn start_error(admin: bool, err: &Error) -> Fail {
    match err {
        Error::Busy => Fail::new(409, "Another game is running on this PC, so this one can't start until it's closed."),
        Error::NotPaired => {
            Fail::new(409, "This PC no longer trusts this server. An administrator has to pair it again.").with_flag("needPair")
        }
        Error::CertChanged => Fail::new(409, "Something other than the PC that was paired answered, so it wasn't trusted."),
        Error::Status { message, .. } => Fail::new(502, format!("The PC couldn't start it. {message}")),
        e if admin => Fail::new(502, state_for(true, Err(clone_err(e))).message),
        _ => Fail::new(502, "This PC couldn't be reached. It may be asleep or off, or its game-streaming host may not be running."),
    }
}

fn clone_err(e: &Error) -> Error {
    match e {
        Error::Refused => Error::Refused,
        Error::NoAnswer => Error::NoAnswer,
        Error::Blocked(s) => Error::Blocked(s.clone()),
        _ => Error::BadAnswer,
    }
}

/// Why a PC that was woken for a game didn't get as far as starting it.
pub fn waited_error(admin: bool, w: Waited) -> Fail {
    match w {
        Waited::Cancelled => Fail::new(409, "Starting was cancelled.").with_flag("cancelled"),
        Waited::TimedOut => {
            Fail::new(502, "The PC didn't wake up in time. Check that Wake-on-LAN is on for it in its settings, then try again.")
                .with_flag("wakeTimedOut")
        }
        Waited::Failed(e) => start_error(admin, &e),
    }
}

fn full() -> Fail {
    Fail::new(503, "This server is already streaming as many games as it's set to. Try again when one has finished.")
}

fn starting() -> Fail {
    Fail::new(409, "Your game is already starting. Give it a moment.")
}

/// A stream as its owner is told of it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct SessionView {
    /// Its id.
    pub id: String,
    /// The game's name.
    pub title: String,
    /// Picture width, once the PC has said.
    #[serde(skip_serializing_if = "is_zero")]
    pub width: u32,
    /// Picture height.
    #[serde(skip_serializing_if = "is_zero")]
    pub height: u32,
    /// Frames a second.
    #[serde(skip_serializing_if = "is_zero")]
    pub fps: u32,
}

fn is_zero(n: &u32) -> bool {
    *n == 0
}

fn view_of(s: &Streaming) -> SessionView {
    let i = s.session.info();
    SessionView { id: s.id.clone(), title: s.title.clone(), width: i.width, height: i.height, fps: i.fps }
}

/// Whether a PC is over the internet, which gets smaller packets and a remote stream's timing.
pub fn is_remote(ip: &str) -> bool {
    ip.parse::<IpAddr>().is_ok_and(|a| classify(a) == Reach::Public)
}

fn random<const N: usize>() -> Res<[u8; N]> {
    let mut b = [0u8; N];
    getrandom::fill(&mut b).map_err(|e| Fail::new(500, e.to_string()))?;
    Ok(b)
}

fn hex(b: &[u8]) -> String {
    use std::fmt::Write;
    b.iter().fold(String::new(), |mut s, x| {
        let _ = write!(s, "{x:02x}");
        s
    })
}

/// The address a person's own Moonlight should use, or none. Away from home it is the one an
/// administrator gave for that, if any; a PC that is this server itself is known here as this
/// machine, which means nothing to anyone else.
pub fn address_for(rig: &Rig, away: bool) -> String {
    if away {
        return rig.remote_address.clone();
    }
    if rig.is_local() || matches!(rig.address.as_str(), "localhost") || rig.address.parse::<IpAddr>().is_ok_and(|a| a.is_loopback()) {
        return String::new();
    }
    rig.address.clone()
}

impl App {
    /// What viewers' sockets are told to be like, from the settings.
    pub fn media_plan(&self, set: &Settings) -> MediaPlan {
        MediaPlan {
            port: set.media_port,
            public_ip: set.public_ip.parse::<IpAddr>().ok(),
            stun: set.stun_servers(),
            loopback: self.tuning.loopback_media,
        }
    }

    /// The PC and app of a game this person may see.
    pub async fn game(&self, who: &Who, h: &Hosts, item: &str) -> Res<(Rig, i64, String)> {
        if !who.allowed() {
            return Err(Fail::new(403, "Games aren't turned on for this account."));
        }
        library::game_of(&h.me, &self.store, item).await
    }

    /// What this device can do to play this game. It starts nothing on the PC.
    pub async fn play_plan(&self, who: &Who, set: &Settings, h: &Hosts, item: &str, dev: Device) -> Res<PlayView> {
        let (rig, app, title) = self.game(who, h, item).await?;
        let dev = dev.cleaned();
        let st = self.status(&rig).await;
        let address = address_for(&rig, set.away);
        let t = Target {
            rig_name: rig.name.clone(),
            address: address.clone(),
            port: rig.port,
            uuid: rig.uuid.clone(),
            app_id: app,
            app_name: title.clone(),
            away: set.away,
        };
        let view = self.view_of(who, &rig).await;
        let mut ready = matches!(st.state.as_str(), "online" | "busy");
        let mut message = String::new();
        if st.state == "busy" && st.current_app != app {
            ready = false;
            let name = st.current_game.clone().unwrap_or_else(|| "Another game".into());
            message = format!("{name} is running on this PC, so this one can't start until it's closed.");
        } else if !ready {
            message = view.message.clone();
        }
        let setup = if !address.is_empty() && !dev.os.is_empty() { ways::setup_steps(&rig.name, &address, rig.port) } else { Vec::new() };
        if set.away && address.is_empty() {
            message = format!(
                "{message} You're away from home, and a streaming app can't reach this PC from here unless you connect both to a private network first: see the guide."
            )
            .trim()
            .to_owned();
        }
        let may_join = self.may_join(&rig, &st, app, &who.id, who.admin);
        let in_page = set.media_port.is_some() && ready && may_join;
        Ok(PlayView {
            rig: view,
            game: GameView { id: item.into(), title },
            away: set.away,
            ready,
            may_join,
            message,
            methods: ways::plan(&dev, &t, in_page),
            install: ways::install_for(&dev.os),
            setup,
        })
    }

    /// Starts a game on the PC from here, so a device with no way to be handed a game (an Apple
    /// TV) can pick it up in Moonlight with Resume.
    pub async fn start_on_pc(&self, who: &Who, h: &Hosts, item: &str) -> Res<Value> {
        let (rig, app, title) = self.game(who, h, item).await?;
        let client = self.client(&rig, true).await?;
        client.start_only(app).await.map_err(|e| start_error(who.admin, &e))?;
        {
            let mut st = self.st();
            st.starter.insert(rig.id, (who.id.clone(), app));
            st.statuses.remove(&rig.id);
        }
        eprintln!("wittyrigs: a game was started on a PC (account {})", who.id);
        Ok(json!({
            "ok": true,
            "steps": ["Open the Moonlight app.".to_owned(), format!("Choose {}.", rig.name), format!("Choose {title}, then Resume.")],
        }))
    }

    /// Plays a PC's game in the page, for one person.
    pub async fn stream(self: &Arc<Self>, who: &Who, set: &Settings, h: &Hosts, item: &str, req: PlayRequest) -> Res<SessionView> {
        let (rig, app, title) = self.game(who, h, item).await?;
        if set.media_port.is_none() {
            return Err(Fail::udp_not_granted());
        }
        let q = req.clean();
        let st = self.status_now(&rig).await;
        if !self.may_join(&rig, &st, app, &who.id, who.admin) {
            return Err(Fail::new(409, "Something else is running on this PC, so this can't start until it's closed."));
        }
        let s = self.start_stream(who, set, &rig, app, &title, q).await?;
        {
            let mut state = self.st();
            state.starter.insert(rig.id, (who.id.clone(), app));
            state.statuses.remove(&rig.id);
        }
        Ok(view_of(&s))
    }

    async fn start_stream(self: &Arc<Self>, who: &Who, set: &Settings, rig: &Rig, app: i64, title: &str, q: Clean) -> Res<Arc<Streaming>> {
        {
            let mut st = self.st();
            let mine = st.sessions.values().filter(|s| s.user == who.id).count();
            let others = st.sessions.len() - mine + st.starting.len();
            if st.starting.contains(&who.id) {
                return Err(starting());
            }
            if others >= set.max_streams {
                return Err(full());
            }
            st.starting.insert(who.id.clone());
        }
        // Held until the person is no longer counted as starting, so a cancel can be followed by a start.
        let start = self.starts.begin(&who.id);
        let r = self.start_stream_inner(who, set, rig, app, title, q, &start).await;
        self.st().starting.remove(&who.id);
        drop(start);
        r
    }

    #[allow(clippy::too_many_arguments)]
    async fn start_stream_inner(
        self: &Arc<Self>,
        who: &Who,
        set: &Settings,
        rig: &Rig,
        app: i64,
        title: &str,
        q: Clean,
        start: &Start,
    ) -> Res<Arc<Streaming>> {
        let admin = who.admin;
        let client = self.client(rig, true).await?;
        // A PC that is asleep is woken, and waited for, rather than turned away.
        let wake = || self.send_wake(who, rig).is_ok();
        let info = start.awake(&client, self.tuning.wake_wait, wake).await.map_err(|w| waited_error(admin, w))?;
        let ip = resolve_allowed(client.address(), Self::policy(rig)).await.map_err(|e| start_error(admin, &e))?;
        let o = StreamOptions {
            app_id: app,
            width: q.width,
            height: q.height,
            fps: q.fps,
            key: random()?,
            iv: random()?,
            ..StreamOptions::default()
        };
        if info.current_game != 0 && info.current_game != app {
            return Err(start_error(admin, &Error::Busy));
        }
        // One stream per person: starting another ends the last one, as with any game here. Only now
        // that this one can go ahead, as a refusal shouldn't cost anyone what they were playing.
        let mine: Vec<_> = self.st().sessions.values().filter(|s| s.user == who.id).cloned().collect();
        for s in mine {
            s.session.close();
        }
        let launched =
            if info.current_game == 0 { client.launch(&o).await } else { client.resume(&o).await }.map_err(|e| start_error(admin, &e))?;
        let rtsp = clean_session_url(&launched.session_url, &ip).map_err(|e| start_error(admin, &e))?;
        let sid = hex(&random::<16>()?);
        let remote = is_remote(&ip);
        let mut config = StreamConfig::new(ip, info.version.clone(), o.key, o.iv);
        config.rtsp_url = Some(rtsp);
        config.codec_modes = u32::try_from(info.codec_modes).unwrap_or(0);
        config.width = q.width;
        config.height = q.height;
        config.fps = q.fps;
        config.bitrate_kbps = q.bitrate;
        config.packet_size = if remote { 1024 } else { 1392 };
        config.remote = if remote { Remote::Remote } else { Remote::Local };
        let opts = Options {
            config,
            launch: self.launcher.clone(),
            plan: self.media_plan(set),
            transports: self.transports.clone(),
            no_viewer_limit: self.tuning.no_viewer_limit,
            start_limit: self.tuning.start_limit,
        };
        let (me, id) = (self.clone(), sid.clone());
        let session = Session::start(opts, move |_reason| {
            me.st().sessions.remove(&id);
            eprintln!("wittyrigs: a stream ended");
        })
        .await
        .map_err(|e| Fail::new(502, e))?;
        let st = Arc::new(Streaming { id: sid.clone(), user: who.id.clone(), rig: rig.id, title: title.into(), client, session });
        self.st().sessions.insert(sid.clone(), st.clone());
        if st.session.ended() {
            // Before it was listed, so nothing else would take it off.
            self.st().sessions.remove(&sid);
            return Err(Fail::new(502, "the stream ended as it started"));
        }
        eprintln!("wittyrigs: a stream started (account {}, encrypted)", who.id);
        Ok(st)
    }

    /// What this person's game is waiting for, if one is on its way.
    pub fn start_progress(&self, who: &Who) -> Value {
        self.starts.phase(&who.id).map_or_else(|| json!({}), |p| json!({ "phase": p }))
    }

    /// Gives up the game that is on its way.
    pub async fn start_cancel(&self, who: &Who) -> Value {
        json!({ "ok": true, "cancelled": self.starts.cancel(&who.id).await })
    }

    /// A stream of this person's. Someone else's has "ended".
    pub fn stream_for(&self, who: &Who, sid: &str) -> Res<Arc<Streaming>> {
        match self.st().sessions.get(sid) {
            Some(s) if s.user == who.id => Ok(s.clone()),
            _ => Err(Fail::new(404, "That stream has ended.")),
        }
    }

    /// A stream's size and rate.
    pub fn session(&self, who: &Who, sid: &str) -> Res<SessionView> {
        Ok(view_of(&*self.stream_for(who, sid)?))
    }

    /// The browser's offer, and the answer.
    pub async fn webrtc(&self, who: &Who, sid: &str, sdp: &str) -> Res<String> {
        let s = self.stream_for(who, sid)?;
        if sdp.len() > MAX_OFFER {
            return Err(Fail::new(400, "That offer couldn't be read."));
        }
        match tokio::time::timeout(OFFER_TIME, s.session.offer(sdp)).await {
            Ok(Ok(a)) => Ok(a),
            Ok(Err(e)) => Err(Fail::new(502, e)),
            Err(_) => Err(Fail::new(502, "the offer took too long to answer")),
        }
    }

    /// Stops streaming, and with `quit` ends the game too.
    pub async fn end(&self, who: &Who, sid: &str, quit: bool) -> Res<Value> {
        let s = self.stream_for(who, sid)?;
        s.session.close();
        if quit {
            if let Err(e) = s.client.quit().await {
                eprintln!("wittyrigs: ending the game: {e}");
            }
            self.forget_status(s.rig);
        }
        Ok(json!({ "ok": true }))
    }
}
