// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors

//! The page commands (`wittyrigs:<name>`, module API `uiCommand`): what the buttons of the game PC pages do, as
//! the person looking. Each answers 200 with an SDUI Answer: `{"refresh": true}` when there is nothing more to
//! say, and `errors` (by control name) when what a form was given can't be kept, which leaves the form open.

use crate::{
    fail::Fail,
    rigs::{DevicePin, Update},
    routes::gate,
};
use serde_json::{Value, json};
use witty::{
    Cx, Problem,
    module::{CommandAnswer, CommandRequest},
};

/// The names a page's commands have, as the module registers them.
pub const NAMES: [&str; 15] = [
    "rig.add",
    "rig.new",
    "rig.update",
    "rig.device",
    "rig.wake",
    "rig.quit",
    "rig.pair",
    "rig.pairCancel",
    "rig.sync",
    "rig.remove",
    "app.show",
    "app.hide",
    "game.start",
    "local.on",
    "local.off",
];

/// The Answer for an object: what an app is told.
pub(crate) fn answer(v: Value) -> CommandAnswer {
    match v {
        Value::Object(m) => m.into_iter().collect(),
        _ => CommandAnswer::new(),
    }
}

/// Ask for the page again, and say nothing more.
pub(crate) fn refresh() -> CommandAnswer {
    answer(json!({"refresh": true}))
}

/// A form's wrong field: 200, and the form stays open.
pub(crate) fn errors(field: &str, message: &str) -> CommandAnswer {
    answer(json!({"errors": {field: message}}))
}

fn problem(f: Fail) -> Problem {
    f.problem()
}

/// A refusal of what was typed is the field's error; any other is a failure.
fn field(r: Result<(), Fail>, name: &str) -> Result<CommandAnswer, Problem> {
    match r {
        Ok(()) => Ok(refresh()),
        Err(f) if matches!(f.status, 400 | 422) => Ok(errors(name, &f.message)),
        Err(f) => Err(problem(f)),
    }
}

fn text(q: &CommandRequest, key: &str) -> Option<String> {
    q.params.get(key).and_then(Value::as_str).map(str::to_owned)
}

fn flag(q: &CommandRequest, key: &str) -> bool {
    q.params.get(key).and_then(Value::as_bool).unwrap_or(false)
}

/// What a form sends for a changed PC: an empty address or hardware address means "as it is".
pub(crate) fn update_of(q: &CommandRequest) -> Update {
    let keep = |v: Option<String>| v.filter(|s| !s.trim().is_empty());
    Update {
        name: text(q, "name"),
        address: keep(text(q, "address")),
        remote_address: text(q, "remoteAddress"),
        mac: keep(text(q, "mac")),
        confirm_public: flag(q, "confirmPublic"),
    }
}

/// Runs one command, named without the module's prefix.
pub async fn run(cx: Cx, name: &'static str, q: CommandRequest) -> Result<CommandAnswer, Problem> {
    let (a, who, h) = gate(&cx).await.map_err(problem)?;
    let item = q.item.clone().unwrap_or_default();
    match name {
        "rig.add" | "rig.new" => {
            crate::rigs::admin(&who).map_err(problem)?;
            let address = if name == "rig.add" { item } else { text(&q, "address").unwrap_or_default() };
            let rig_name = text(&q, "name").unwrap_or_default();
            field(a.add(&who, &h, &address, &rig_name, flag(&q, "confirmPublic")).await.map(|_| ()), "address")
        }
        "rig.update" => {
            crate::rigs::admin(&who).map_err(problem)?;
            field(a.update(&who, &h, &item, update_of(&q)).await.map(|_| ()), "address")
        }
        "rig.device" => {
            crate::rigs::admin(&who).map_err(problem)?;
            let b: DevicePin = serde_json::from_value(Value::Object(q.params.clone().into_iter().collect()))
                .map_err(|_| Problem::mismatch("the PIN's details couldn't be read"))?;
            field(a.device_pin(&who, &h, &item, &b).await.map(|_| ()), "pin")
        }
        "rig.wake" => a.wake(&who, &h, &item).await.map(|_| refresh()).map_err(problem),
        "rig.quit" => a.quit(&who, &h, &item).await.map(|_| refresh()).map_err(problem),
        "rig.pair" => a.start_pair(&who, &h, &item).await.map(|_| refresh()).map_err(problem),
        "rig.pairCancel" => a.pair_cancel(&who, &h, &item).await.map(|_| refresh()).map_err(problem),
        "rig.remove" => a.remove(&who, &h, &item).await.map(|_| refresh()).map_err(problem),
        "rig.sync" => {
            crate::rigs::admin(&who).map_err(problem)?;
            let rig = a.rig_for(&who, &h, &item).await.map_err(problem)?;
            a.sync_rig(&h.module, rig.id).await.map(|_| refresh()).map_err(problem)
        }
        "app.show" | "app.hide" => {
            crate::rigs::admin(&who).map_err(problem)?;
            let rig = a.rig_for(&who, &h, &item).await.map_err(problem)?;
            let app = q.params.get("app").and_then(Value::as_i64).unwrap_or(0);
            a.show_app(&h, rig.id, app, name == "app.show").await.map(|_| refresh()).map_err(problem)
        }
        "game.start" => a.start_on_pc(&who, &h, &item).await.map(|_| refresh()).map_err(problem),
        "local.on" | "local.off" => {
            crate::rigs::admin(&who).map_err(problem)?;
            a.set_local(&who, &h, name == "local.on").await.map(|_| refresh()).map_err(problem)
        }
        other => Err(Problem::not_answered(&format!("the command {other}"))),
    }
}
