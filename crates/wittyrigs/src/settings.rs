// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors

//! The settings an administrator leaves (settings.json), read as the types it declares, and who is
//! asking.

use serde_json::Value;
use std::collections::BTreeMap;
use witty::module::Person;
use wittycouch::play::PlayRequest;

/// What an administrator set.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Settings {
    /// Streams at once, 1 to 16.
    pub max_streams: usize,
    /// The UDP port the host granted for the stream's media (not a setting: `settings_of` fills it);
    /// `None` when UDP isn't granted, and games can't play in the page.
    pub media_port: Option<u16>,
    /// The address remote players are told this server has.
    pub public_ip: String,
    /// STUN servers for remote players, separated by commas or spaces.
    pub stun: String,
    /// What the person asking chose for their streams (their own settings): a 0 is a choice not
    /// made, which the device's own default fills.
    pub chosen: PlayRequest,
    /// The request came from outside the server's own network (not a setting: `settings_of` fills it
    /// from the request).
    pub away: bool,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            max_streams: 2,
            media_port: None,
            public_ip: String::new(),
            stun: String::new(),
            chosen: PlayRequest::default(),
            away: false,
        }
    }
}

/// A text setting; anything else counts as not set.
fn text(v: &Value) -> Option<String> {
    v.as_str().map(str::to_owned)
}

/// A whole-number setting, or `def` when it isn't one.
fn num(values: &BTreeMap<String, Value>, key: &str, def: i64) -> i64 {
    values.get(key).and_then(Value::as_i64).unwrap_or(def)
}

impl Settings {
    /// The settings from the host's `values`.
    pub fn from_values(values: &BTreeMap<String, Value>) -> Self {
        let max = num(values, "maxStreams", 2);
        Self {
            max_streams: if max < 1 { 2 } else { usize::try_from(max.min(16)).unwrap_or(2) },
            media_port: None,
            public_ip: values.get("publicIp").and_then(text).unwrap_or_default().trim().to_owned(),
            stun: values.get("stun").and_then(text).unwrap_or_default().trim().to_owned(),
            chosen: PlayRequest::default(),
            away: false,
        }
    }

    /// The settings the host answered: the administrator's, and the calling person's own choices.
    pub fn from_host(s: &witty::host::Settings) -> Self {
        Self { chosen: PlayRequest::chosen(s), ..Self::from_values(&s.values) }
    }

    /// The STUN servers, as written separated by commas or spaces.
    pub fn stun_servers(&self) -> Vec<String> {
        self.stun.replace(',', " ").split_whitespace().map(str::to_owned).collect()
    }
}

/// Who is asking.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Who {
    /// The person's id, any text the server gives them; empty is nobody.
    pub id: String,
    /// An administrator.
    pub admin: bool,
    /// Parental features turned off for this profile.
    pub limits: Vec<String>,
}

impl Who {
    /// Who a host call says is asking.
    pub fn of(p: &Person) -> Self {
        Self { id: p.id.clone(), admin: p.admin, limits: p.limits.clone() }
    }

    /// Whether this profile may use games: somebody signed in whom nobody has kept from them.
    pub fn allowed(&self) -> bool {
        !self.id.is_empty() && (self.admin || !self.limits.iter().any(|l| l == "games"))
    }
}
