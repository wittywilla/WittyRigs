// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors

//! The game PCs, their games and the module's one switch, in one small JSON file in the module's
//! data folder. A server has a handful of PCs, so the whole list lives in memory and is written
//! (beside, then moved into place) when it changes: no database, nothing to start, and a crash
//! leaves the old file. The certificate kept for a PC is the PC's own, which isn't secret: this
//! module's own key is in a file of its own (`identity/`).

use serde::{Deserialize, Serialize};
use std::{
    io,
    path::{Path, PathBuf},
    sync::Mutex,
};

/// The file's name in the module's folder.
pub const FILE: &str = "wittyrigs.json";

/// One thing a PC offers, and what was done with it in the library.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AppRec {
    /// Its number on the PC.
    pub id: i64,
    /// Its name.
    pub title: String,
    /// It is in the library.
    #[serde(default)]
    pub shown: bool,
    /// Its item in the library, once it has one.
    #[serde(default)]
    pub item: Option<String>,
    /// The hash of the picture last given to the item, or `none` when the PC has only a default one.
    #[serde(default)]
    pub art: String,
}

/// A game PC as it is kept.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Rig {
    /// Its number, unique in this module.
    pub id: i64,
    /// The library of the server that holds its games.
    pub library: String,
    /// What it is called.
    pub name: String,
    /// Its address, as typed or found.
    pub address: String,
    /// The base port, 0 for the usual one.
    #[serde(default)]
    pub port: u16,
    /// Where Moonlight reaches it from away from home.
    #[serde(default)]
    pub remote_address: String,
    /// It is over the internet, not on a private network.
    #[serde(default)]
    pub public: bool,
    /// The PC's own id, which keeps one PC from being added twice.
    #[serde(default)]
    pub uuid: String,
    /// Its hardware address, for waking it.
    #[serde(default)]
    pub mac: String,
    /// The certificate it was paired with (PEM); empty before pairing.
    #[serde(default)]
    pub cert: String,
    /// When it was paired, in seconds; 0 before.
    #[serde(default)]
    pub paired_at: i64,
    /// When it was added, in seconds.
    #[serde(default)]
    pub created_at: i64,
    /// What it offers, as last read.
    #[serde(default)]
    pub apps: Vec<AppRec>,
    /// It is this server's own game-streaming host, whose address is this machine.
    #[serde(default)]
    pub local: bool,
}

impl Rig {
    /// This server's own game-streaming host.
    pub fn is_local(&self) -> bool {
        self.local
    }
}

#[derive(Debug, Default, Serialize, Deserialize)]
struct Data {
    #[serde(default)]
    next: i64,
    #[serde(default)]
    local: bool,
    #[serde(default)]
    rigs: Vec<Rig>,
}

/// The list of PCs.
#[derive(Debug)]
pub struct Store {
    path: PathBuf,
    data: Mutex<Data>,
}

/// The time now, in seconds.
pub fn now() -> i64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| i64::try_from(d.as_secs()).unwrap_or(0))
}

impl Store {
    /// Opens (or starts) the list in `dir`.
    pub fn open(dir: &Path) -> io::Result<Self> {
        std::fs::create_dir_all(dir)?;
        let path = dir.join(FILE);
        let data = match std::fs::read(&path) {
            Ok(b) => serde_json::from_slice(&b).map_err(|e| io::Error::new(io::ErrorKind::InvalidData, format!("{FILE}: {e}")))?,
            Err(e) if e.kind() == io::ErrorKind::NotFound => Data::default(),
            Err(e) => return Err(e),
        };
        Ok(Self { path, data: Mutex::new(data) })
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, Data> {
        self.data.lock().unwrap_or_else(std::sync::PoisonError::into_inner)
    }

    fn save(&self, d: &Data) -> io::Result<()> {
        let tmp = self.path.with_extension("json.tmp");
        std::fs::write(&tmp, serde_json::to_vec(d)?)?;
        std::fs::rename(&tmp, &self.path)
    }

    /// Every PC, by name without regard to case.
    pub fn rigs(&self) -> Vec<Rig> {
        let mut v = self.lock().rigs.clone();
        v.sort_by_key(|r| (r.name.to_lowercase(), r.id));
        v
    }

    /// One PC.
    pub fn get(&self, id: i64) -> Option<Rig> {
        self.lock().rigs.iter().find(|r| r.id == id).cloned()
    }

    /// The PC whose games a library holds.
    pub fn by_library(&self, library: &str) -> Option<Rig> {
        self.lock().rigs.iter().find(|r| r.library == library).cloned()
    }

    /// This server's own game-streaming host, when it has been added.
    pub fn local_rig(&self) -> Option<Rig> {
        self.lock().rigs.iter().find(|r| r.is_local()).cloned()
    }

    /// Adds a PC, giving it its number.
    pub fn insert(&self, mut rig: Rig) -> io::Result<Rig> {
        let mut d = self.lock();
        d.next += 1;
        rig.id = d.next;
        rig.created_at = now();
        d.rigs.push(rig.clone());
        self.save(&d)?;
        Ok(rig)
    }

    /// Changes a PC; none when it isn't there.
    pub fn edit(&self, id: i64, f: impl FnOnce(&mut Rig)) -> io::Result<Option<Rig>> {
        let mut d = self.lock();
        let Some(r) = d.rigs.iter_mut().find(|r| r.id == id) else { return Ok(None) };
        f(r);
        let r = r.clone();
        self.save(&d)?;
        Ok(Some(r))
    }

    /// Forgets a PC.
    pub fn remove(&self, id: i64) -> io::Result<Option<Rig>> {
        let mut d = self.lock();
        let Some(i) = d.rigs.iter().position(|r| r.id == id) else { return Ok(None) };
        let r = d.rigs.remove(i);
        self.save(&d)?;
        Ok(Some(r))
    }

    /// Whether this server's own game-streaming host is offered.
    pub fn local(&self) -> bool {
        self.lock().local
    }

    /// Turns the offer of this server's own game-streaming host on or off.
    pub fn set_local(&self, on: bool) -> io::Result<()> {
        let mut d = self.lock();
        d.local = on;
        self.save(&d)
    }
}
