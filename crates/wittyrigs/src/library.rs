// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors

//! What this module asks of the server about the libraries it holds: one per PC, with an item for
//! each game it shows. The server decides who sees them; this only keeps them as the PC says.

use crate::{
    fail::{Fail, Res},
    store::{AppRec, Rig},
};
use serde_json::json;
use std::collections::BTreeMap;
use witty::{
    HostClient,
    host::{LibraryEntry, LibraryNew, LibraryRename, ListItemsParams},
};

/// The kind of library a PC's games are held in (declared in witty.json).
pub const KIND: &str = "rig";
/// The kind of item a game is.
pub const GAME: &str = "game";
/// The most a tag may say.
const MAX_TAG: usize = 64;

/// The module and the person it acts for, as the host knows each: what only the module may do (keep
/// libraries) goes through `module`, and what a person may see is asked as that person through `me`.
#[derive(Clone)]
pub struct Hosts {
    /// As the module itself.
    pub module: HostClient,
    /// As the person asking.
    pub me: HostClient,
}

/// The path of a PC's game: unique in its library, and naming nothing on disk or network.
pub fn path_of(rig: i64, app: i64) -> String {
    format!("rig://{rig}/{app}")
}

/// What a game's item says about where it plays, which is how the item leads back to its PC.
pub fn fields_of(rig: i64, app: i64) -> BTreeMap<String, serde_json::Value> {
    [("wittyrigs.rig".to_owned(), json!(rig)), ("wittyrigs.app".to_owned(), json!(app))].into()
}

/// The items of a PC's library: each game it shows.
pub fn entries_for(rig: &Rig, apps: &[AppRec]) -> Vec<LibraryEntry> {
    let tag: String = format!("Plays on {}", rig.name).chars().take(MAX_TAG).collect();
    apps.iter()
        .filter(|a| a.shown && !a.title.trim().is_empty())
        .map(|a| LibraryEntry {
            path: path_of(rig.id, a.id),
            kind: GAME.into(),
            title: a.title.chars().take(500).collect(),
            tags: vec![tag.clone()],
            fields: fields_of(rig.id, a.id),
            rating: None,
            module_kind: None,
            file: None,
        })
        .collect()
}

/// Makes a library for a PC.
pub async fn create(host: &HostClient, name: &str) -> Res<String> {
    Ok(host.create_library(&LibraryNew { name: name.into(), kind: KIND.into(), folder: None }).await?.id)
}

/// Renames a PC's library.
pub async fn rename(host: &HostClient, id: &str, name: &str) -> Res<()> {
    host.rename_library(id, &LibraryRename { name: name.into() }).await?;
    Ok(())
}

/// Removes a library with its items. One that is gone already is as good.
pub async fn delete(host: &HostClient, id: &str) -> Res<()> {
    match host.delete_library(id).await {
        Ok(()) => Ok(()),
        Err(p) if p.status == 404 => Ok(()),
        Err(p) => Err(p.into()),
    }
}

/// Whether this person may see anything in a library: a Kids profile with nothing unlocked doesn't
/// learn that a PC exists.
pub async fn can_see(me: &HostClient, library: &str) -> bool {
    let q = ListItemsParams { library: Some(library.into()), limit: Some(1), ..ListItemsParams::default() };
    me.list_items(&q).await.is_ok_and(|p| !p.items.is_empty())
}

/// One game of a PC, found from its item as this person may see it: the PC, and which of its apps.
pub async fn game_of(me: &HostClient, store: &crate::store::Store, item: &str) -> Res<(Rig, i64, String)> {
    let it = me.get_item(item, &witty::host::GetItemParams::default()).await.map_err(|_| Fail::new(404, "not found"))?;
    let num = |k: &str| it.fields.get(k).and_then(serde_json::Value::as_i64);
    let (Some(rig), Some(app)) = (num("wittyrigs.rig"), num("wittyrigs.app")) else { return Err(Fail::new(404, "not found")) };
    let rig = store.get(rig).filter(|r| r.library == it.library).ok_or_else(|| Fail::new(404, "not found"))?;
    if it.kind != GAME {
        return Err(Fail::new(404, "not found"));
    }
    Ok((rig, app, it.title))
}
