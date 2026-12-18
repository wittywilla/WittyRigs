// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors

//! What a PC offers, and keeping its library the same: each game it offers is an item of the PC's
//! library (except the desktop-like ones, until an administrator says otherwise), with the picture
//! the PC has for it. A PC that doesn't answer changes nothing, so a sleeping PC keeps its games.

use crate::{
    app::{App, MAX_APP_ART, MAX_APPS, SYNC_EVERY, state_for},
    fail::{Fail, Res},
    library::{self, Hosts},
    store::{AppRec, Rig},
};
use futures_util::{StreamExt, stream};
use serde::Serialize;
use sha2::{Digest, Sha256};
use std::{collections::HashMap, sync::Arc, time::Instant};
use witty::HostClient;

/// What a picture is when the PC has only its one default picture for an app.
const NO_ART: &str = "none";

/// Apps that hand over the whole computer rather than a game.
pub fn desktop_like(title: &str) -> bool {
    const WORDS: [&str; 7] = ["desktop", "terminal", "powershell", "command prompt", "cmd", "file explorer", "task manager"];
    let t = title.to_lowercase();
    WORDS.iter().any(|w| {
        t.match_indices(w).any(|(i, _)| {
            let word = |c: char| c.is_alphanumeric() || c == '_';
            let before = t[..i].chars().next_back().is_none_or(|c| !word(c));
            let after = t[i + w.len()..].chars().next().is_none_or(|c| !word(c));
            before && after
        })
    })
}

/// One of a PC's apps as an administrator sees it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct AppView {
    /// Its number on the PC.
    pub id: i64,
    /// Its name.
    pub title: String,
    /// It is in the library.
    pub shown: bool,
    /// Its item in the library.
    #[serde(rename = "itemId")]
    pub item_id: Option<String>,
}

/// What a PC said about the picture of one app.
enum Art {
    /// It couldn't say, which changes nothing.
    Unknown,
    /// It has only its default one.
    Default,
    /// A picture of its own.
    Own { sum: String, data: Vec<u8>, content_type: &'static str },
}

fn hex(b: &[u8]) -> String {
    use std::fmt::Write;
    b.iter().fold(String::new(), |mut s, x| {
        let _ = write!(s, "{x:02x}");
        s
    })
}

/// The apps of a PC, by name without regard to case.
pub fn views_of(rig: &Rig) -> Vec<AppView> {
    let mut v: Vec<AppView> =
        rig.apps.iter().map(|a| AppView { id: a.id, title: a.title.clone(), shown: a.shown, item_id: a.item.clone() }).collect();
    v.sort_by_key(|a| (a.title.to_lowercase(), a.id));
    v
}

impl App {
    fn rig_lock(&self, id: i64) -> Arc<tokio::sync::Mutex<()>> {
        self.st().syncing.entry(id).or_default().clone()
    }

    /// Puts a PC's shown games into its library, as the whole of it, and notes each one's item.
    async fn publish(&self, host: &HostClient, rig: &Rig, apps: &mut [AppRec]) -> Res<()> {
        let ids = host.put_library_items(&rig.library, &library::entries_for(rig, apps)).await?;
        let by_path: HashMap<String, String> = ids.into_iter().map(|i| (i.path, i.id)).collect();
        for a in apps.iter_mut() {
            a.item = if a.shown { by_path.get(&library::path_of(rig.id, a.id)).cloned() } else { None };
            if !a.shown {
                a.art.clear();
            }
        }
        Ok(())
    }

    /// Brings a PC's library in line with what it offers now, pictures too.
    pub async fn sync_rig(&self, host: &HostClient, id: i64) -> Res<Vec<AppView>> {
        let lock = self.rig_lock(id);
        let _one = lock.lock().await;
        self.st().last_sync.insert(id, Instant::now());
        let rig = self.store.get(id).ok_or_else(|| Fail::new(404, "not found"))?;
        let client = self.client(&rig, true).await?;
        let mut offered = client.apps().await.map_err(|e| Fail::new(502, state_for(!rig.cert.is_empty(), Err(e)).message))?;
        offered.truncate(MAX_APPS);
        // A picture shared by several apps is the PC's default: that's no art, and a tile with the
        // game's name looks better. An app whose picture can't be had changes nothing.
        let ids: Vec<i64> = offered.iter().map(|a| a.id).collect();
        let fetched: Vec<Option<(Vec<u8>, &'static str)>> = stream::iter(ids)
            .map(|app| {
                let client = &client;
                async move { client.app_image(app).await.ok().filter(|(d, _)| !d.is_empty() && d.len() <= MAX_APP_ART) }
            })
            .buffered(4)
            .collect()
            .await;
        let sums: Vec<Option<String>> = fetched.iter().map(|f| f.as_ref().map(|(d, _)| hex(&Sha256::digest(d)))).collect();
        let mut seen: HashMap<&str, usize> = HashMap::new();
        for s in sums.iter().flatten() {
            *seen.entry(s).or_default() += 1;
        }
        let mut art: HashMap<i64, Art> = HashMap::new();
        for ((a, f), s) in offered.iter().zip(fetched).zip(&sums) {
            art.insert(
                a.id,
                match (f, s) {
                    (Some((data, content_type)), Some(sum)) if seen.get(sum.as_str()) == Some(&1) => {
                        Art::Own { sum: sum.clone(), data, content_type }
                    }
                    (Some(_), _) => Art::Default,
                    _ => Art::Unknown,
                },
            );
        }
        let before: HashMap<i64, &AppRec> = rig.apps.iter().map(|a| (a.id, a)).collect();
        let mut apps: Vec<AppRec> = offered
            .iter()
            .map(|a| {
                let old = before.get(&a.id);
                AppRec {
                    id: a.id,
                    title: a.title.clone(),
                    shown: old.map_or_else(|| !desktop_like(&a.title), |o| o.shown),
                    item: old.and_then(|o| o.item.clone()),
                    art: old.map(|o| o.art.clone()).unwrap_or_default(),
                }
            })
            .collect();
        let items_before: HashMap<i64, Option<String>> = apps.iter().map(|a| (a.id, a.item.clone())).collect();
        self.publish(host, &rig, &mut apps).await?;
        for a in apps.iter_mut().filter(|a| a.shown) {
            let Some(item) = a.item.clone() else { continue };
            let fresh = items_before.get(&a.id) != Some(&Some(item.clone()));
            #[allow(clippy::collapsible_match)]
            match art.remove(&a.id) {
                Some(Art::Own { sum, data, content_type }) if fresh || sum != a.art => {
                    if host.put_item_picture(&item, "poster", content_type, data).await.is_ok() {
                        a.art = sum;
                    }
                }
                Some(Art::Default) if fresh || a.art != NO_ART => {
                    let _ = host.delete_item_picture(&item, "poster").await;
                    a.art = NO_ART.into();
                }
                _ => {}
            }
        }
        let kept = apps.clone();
        self.store.edit(id, |r| r.apps = kept).map_err(|e| Fail::new(500, e.to_string()))?;
        Ok(views_of(&Rig { apps, ..rig }))
    }

    /// Reads a PC's games now and then, when someone is looking at it and it is on.
    pub fn sync_soon(self: &Arc<Self>, host: &HostClient, rig: &Rig) {
        {
            let mut st = self.st();
            if st.last_sync.get(&rig.id).is_some_and(|t| t.elapsed() < SYNC_EVERY) {
                return;
            }
            st.last_sync.insert(rig.id, Instant::now());
        }
        let (app, host, id) = (self.clone(), host.clone(), rig.id);
        tokio::spawn(async move {
            if let Err(f) = app.sync_rig(&host, id).await {
                eprintln!("wittyrigs: reading a PC's games: {}", f.message);
            }
        });
    }

    /// Puts one app in the library, or takes it out.
    pub async fn show_app(&self, h: &Hosts, id: i64, app: i64, shown: bool) -> Res<Vec<AppView>> {
        {
            let lock = self.rig_lock(id);
            let _one = lock.lock().await;
            let rig = self.store.get(id).ok_or_else(|| Fail::new(404, "not found"))?;
            let mut apps = rig.apps.clone();
            let rec = apps.iter_mut().find(|a| a.id == app).ok_or_else(|| Fail::new(404, "not found"))?;
            rec.shown = shown;
            // Its picture comes with the next read.
            rec.art.clear();
            self.publish(&h.module, &rig, &mut apps).await?;
            self.store.edit(id, |r| r.apps = apps).map_err(|e| Fail::new(500, e.to_string()))?;
        }
        if shown {
            // A PC that is off just keeps what it had.
            let _ = self.sync_rig(&h.module, id).await;
        }
        Ok(views_of(&self.store.get(id).ok_or_else(|| Fail::new(404, "not found"))?))
    }

    /// Puts a PC's library back as the store says it is (a rename changes every tag).
    pub async fn republish(&self, host: &HostClient, id: i64) -> Res<()> {
        let lock = self.rig_lock(id);
        let _one = lock.lock().await;
        let rig = self.store.get(id).ok_or_else(|| Fail::new(404, "not found"))?;
        let mut apps = rig.apps.clone();
        self.publish(host, &rig, &mut apps).await?;
        self.store.edit(id, |r| r.apps = apps).map_err(|e| Fail::new(500, e.to_string()))?;
        Ok(())
    }
}
