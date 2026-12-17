// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors

//! The settings an administrator leaves (settings.json), with 0.9's defaults, and who is asking.

use serde_json::Value;
use std::collections::BTreeMap;
use witty::module::Person;

/// What an administrator set.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Settings {
    /// Streams at once, 1 to 16.
    pub max_streams: usize,
    /// The one UDP port the stream's media uses; 0 is any free port.
    pub udp_port: u16,
    /// The address remote players are told this server has.
    pub public_ip: String,
    /// STUN servers for remote players, separated by commas or spaces.
    pub stun: String,
}

impl Default for Settings {
    fn default() -> Self {
        Self { max_streams: 2, udp_port: 0, public_ip: String::new(), stun: String::new() }
    }
}

/// A setting's value as text, whatever type it was written as.
fn text(v: &Value) -> Option<String> {
    match v {
        Value::String(s) => Some(s.clone()),
        Value::Number(n) => n.as_i64().map(|n| n.to_string()).or_else(|| n.as_f64().map(|f| (f as i64).to_string())),
        _ => None,
    }
}

fn num(values: &BTreeMap<String, Value>, key: &str, def: i64) -> i64 {
    values.get(key).and_then(text).and_then(|s| s.trim().parse().ok()).unwrap_or(def)
}

impl Settings {
    /// The settings from the host's `values`.
    pub fn from_values(values: &BTreeMap<String, Value>) -> Self {
        let max = num(values, "maxStreams", 2);
        // Ports at or below 1024 are never used: 0 stands for any free port.
        let port = num(values, "udpPort", 0);
        Self {
            max_streams: if max < 1 { 2 } else { usize::try_from(max.min(16)).unwrap_or(2) },
            udp_port: if port > 1024 { u16::try_from(port).unwrap_or(0) } else { 0 },
            public_ip: values.get("publicIp").and_then(text).unwrap_or_default().trim().to_owned(),
            stun: values.get("stun").and_then(text).unwrap_or_default().trim().to_owned(),
        }
    }

    /// The STUN servers, as written separated by commas or spaces.
    pub fn stun_servers(&self) -> Vec<String> {
        self.stun.replace(',', " ").split_whitespace().map(str::to_owned).collect()
    }
}

/// Who is asking.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Who {
    /// The person's id; 0 or less is nobody.
    pub id: i64,
    /// An administrator.
    pub admin: bool,
    /// Parental features turned off for this profile.
    pub limits: Vec<String>,
}

impl Who {
    /// Who a host call says is asking.
    pub fn of(p: &Person) -> Self {
        Self { id: p.id, admin: p.admin, limits: p.limits.clone() }
    }

    /// Whether this profile may use games: somebody signed in whom nobody has kept from them.
    pub fn allowed(&self) -> bool {
        self.id > 0 && (self.admin || !self.limits.iter().any(|l| l == "games"))
    }
}
