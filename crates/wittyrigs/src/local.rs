// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors

//! This server's own game-streaming host, offered as a game PC: off until an administrator turns it on.

use crate::{
    app::App,
    fail::{Fail, Res},
    library::{self, Hosts},
    rigs::{RigView, admin},
    settings::Who,
    store::Rig,
    sunshine,
};
use serde::Serialize;
use std::time::Duration;
use wittycouch_gamestream::Client;

/// What the library of this server's own game-streaming host is called.
pub const LOCAL_NAME: &str = "This server's games";

/// How this server's own game-streaming host is.
#[derive(Debug, Serialize)]
pub struct LocalStatus {
    /// It is offered.
    pub enabled: bool,
    /// Where it is installed on this machine, or empty.
    pub installed: String,
    /// Its licence.
    pub license: &'static str,
    /// Its project.
    pub source: &'static str,
    /// It answers.
    pub running: bool,
    /// Its entry among the game PCs.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub rig: Option<RigView>,
}

impl App {
    fn local_client(&self) -> Client {
        Client::new("127.0.0.1").with_port(self.tuning.local_port)
    }

    /// Whether Sunshine on this machine is running, and what is offered.
    pub async fn local_state(&self, who: &Who, h: &Hosts) -> Res<LocalStatus> {
        admin(who)?;
        let enabled = self.store.local();
        let mut st = LocalStatus {
            enabled,
            installed: sunshine::find(),
            license: sunshine::LICENSE,
            source: sunshine::SOURCE,
            running: false,
            rig: None,
        };
        if !enabled {
            return Ok(st);
        }
        st.running = matches!(tokio::time::timeout(Duration::from_secs(2), self.local_client().hello()).await, Ok(Ok(_)));
        // Added as soon as it can be, so the library is there once it's paired.
        if st.running
            && let Err(f) = self.ensure_local_rig(h).await
        {
            eprintln!("wittyrigs: {}", f.message);
        }
        if let Some(rig) = self.store.local_rig() {
            st.rig = Some(self.view_of(who, &rig).await);
        }
        Ok(st)
    }

    async fn ensure_local_rig(&self, h: &Hosts) -> Res<()> {
        if self.store.local_rig().is_some() {
            return Ok(());
        }
        let info =
            self.local_client().hello().await.map_err(|_| Fail::new(502, "The game-streaming host on this server didn't answer."))?;
        let library = library::create(&h.module, LOCAL_NAME).await?;
        let rig = Rig {
            id: 0,
            library: library.clone(),
            name: LOCAL_NAME.into(),
            address: "127.0.0.1".into(),
            port: self.tuning.local_port,
            remote_address: String::new(),
            public: false,
            uuid: info.uuid,
            mac: String::new(),
            cert: String::new(),
            paired_at: 0,
            created_at: 0,
            apps: Vec::new(),
            local: true,
        };
        if let Err(e) = self.store.insert(rig) {
            let _ = library::delete(&h.module, &library).await;
            return Err(Fail::new(500, e.to_string()));
        }
        Ok(())
    }

    /// Turns the offer on or off; off takes the PC and its library away.
    pub async fn set_local(&self, who: &Who, h: &Hosts, on: bool) -> Res<LocalStatus> {
        admin(who)?;
        self.store.set_local(on).map_err(|e| Fail::new(500, e.to_string()))?;
        if !on && let Some(rig) = self.store.local_rig() {
            self.remove_rig(h, &rig, true).await?;
        }
        eprintln!("wittyrigs: this server's game-streaming host was turned {} (account {})", if on { "on" } else { "off" }, who.id);
        self.local_state(who, h).await
    }
}
