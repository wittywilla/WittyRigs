// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors

//! What works on each device: playing in the page, and handing over to a separately installed
//! client app where a page can't play. The client apps are other people's projects (GPL-3.0): this
//! only links to them, never bundles or re-hosts them, and passes a game's name to them with care,
//! as the names are free text set on the PC.

use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

/// The usual port of a PC, which an address leaves out.
pub const DEFAULT_PORT: u16 = 47989;
/// The Android client's package.
pub const ANDROID_PACKAGE: &str = "com.limelight";
/// The Android client's way in for a shortcut.
pub const ANDROID_ACTIVITY: &str = "com.limelight.ShortcutTrampoline";

const GPL: &str = "GPL-3.0";
const QT_SOURCE: &str = "https://github.com/moonlight-stream/moonlight-qt";
const ANDROID_SOURCE: &str = "https://github.com/moonlight-stream/moonlight-android";
const IOS_SOURCE: &str = "https://github.com/moonlight-stream/moonlight-ios";
const PLAY_STORE: &str = "https://play.google.com/store/apps/details?id=com.limelight";
/// The client app's package on Android, which `witty.json` lists in `launches`.
pub const ANDROID_PACKAGE: &str = "com.limelight";
const APP_STORE: &str = "https://apps.apple.com/us/app/moonlight-game-streaming/id1000551566";

/// What a device is: which kind of app asks, and on which system.
#[derive(Debug, Clone, Default, PartialEq, Eq, Deserialize)]
pub struct Device {
    /// browser, desktop, android or apple.
    #[serde(default)]
    pub client: String,
    /// windows, mac, linux, chromeos, android, androidtv, firetv, ios or tvos; empty when not known.
    #[serde(default)]
    pub os: String,
}

impl Device {
    /// Values this doesn't know are a browser and no system.
    pub fn cleaned(mut self) -> Self {
        if !["browser", "desktop", "android", "apple"].contains(&self.client.as_str()) {
            self.client = "browser".into();
        }
        if !["windows", "mac", "linux", "chromeos", "android", "androidtv", "firetv", "ios", "tvos"].contains(&self.os.as_str()) {
            self.os.clear();
        }
        self
    }
}

/// A game on a PC, as a device is to reach it.
#[derive(Debug, Clone, Default)]
pub struct Target {
    /// The PC's name.
    pub rig_name: String,
    /// What this device should use from where it is now; empty if nothing works from here.
    pub address: String,
    /// The base port, 0 for the usual one.
    pub port: u16,
    /// The PC's own id.
    pub uuid: String,
    /// The game's number on the PC.
    pub app_id: i64,
    /// The game's name.
    pub app_name: String,
    /// The device is away from home.
    pub away: bool,
}

/// One way to play.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
pub struct Method {
    /// client (in the page), command, intent or steps.
    pub kind: String,
    /// What to call it.
    pub label: String,
    /// One press does it.
    #[serde(rename = "oneClick", skip_serializing_if = "std::ops::Not::not")]
    pub one_click: bool,
    /// A line of help.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub note: String,
    /// The arguments for the client app.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub args: Vec<String>,
    /// A command line to paste.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub text: String,
    /// Android: the app.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub package: String,
    /// Android: where in it.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub activity: String,
    /// Android: what it is given.
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    pub extras: BTreeMap<String, String>,
    /// What to do by hand.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub steps: Vec<String>,
}

/// Where to get a client app.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Install {
    /// What it is called.
    pub name: String,
    /// Where it comes from.
    pub url: String,
    /// A line of help.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub note: String,
    /// Its licence.
    pub license: String,
    /// Its source.
    pub source: String,
}

/// Where to get the client app for a system, from its own project's page or store listing.
pub fn install_for(os: &str) -> Option<Install> {
    let make = |name: &str, url: &str, source: &str, note: &str| Install {
        name: name.into(),
        url: url.into(),
        note: note.into(),
        license: GPL.into(),
        source: source.into(),
    };
    let desktop = |n: &str| make(&format!("Moonlight for {n}"), &format!("{QT_SOURCE}/releases/latest"), QT_SOURCE, "");
    Some(match os {
        "windows" => desktop("Windows"),
        "mac" => desktop("Mac"),
        "linux" => desktop("Linux"),
        "android" | "androidtv" => make(
            "Moonlight for Android",
            PLAY_STORE,
            ANDROID_SOURCE,
            "Android TV and Google TV have it too: search the TV's Play Store for Moonlight.",
        ),
        "firetv" => make("Moonlight for Fire TV", "https://www.amazon.com/gp/product/B00JK4MFN2", ANDROID_SOURCE, ""),
        "ios" => make("Moonlight for iPhone and iPad", APP_STORE, IOS_SOURCE, ""),
        "tvos" => make("Moonlight for Apple TV", APP_STORE, IOS_SOURCE, "On the Apple TV, open the App Store and search for Moonlight."),
        "chromeos" => {
            make("Moonlight for Android", PLAY_STORE, ANDROID_SOURCE, "Chromebooks that run Android apps use the Android version.")
        }
        _ => return None,
    })
}

/// Nothing a program could read as an option, and no line breaks to mislead someone copying a command.
pub fn clean_arg(s: &str) -> bool {
    !s.is_empty() && !s.starts_with('-') && !s.contains(['\r', '\n', '\0'])
}

/// One word of a command line to paste. PowerShell ends a quoted word at curly quotes too, and
/// doubling is its way of keeping any of them; a POSIX shell has no way inside single quotes, and
/// needs the quote stepped out of.
pub fn quoted(os: &str, s: &str) -> String {
    if os == "windows" {
        let body: String = s
            .chars()
            .map(|c| match c {
                '\'' | '\u{2018}' | '\u{2019}' | '\u{201a}' | '\u{201b}' => format!("{c}{c}"),
                c => c.to_string(),
            })
            .collect();
        format!("'{body}'")
    } else {
        format!("'{}'", s.replace('\'', "'\\''"))
    }
}

/// An address with its port, when it isn't the usual one.
pub fn with_port(address: &str, port: u16) -> String {
    let a = if address.contains(':') { format!("[{address}]") } else { address.to_owned() };
    if port == 0 || port == DEFAULT_PORT { a } else { format!("{a}:{port}") }
}

/// The arguments that start a game with the desktop client app, or none when the name can't be passed safely.
pub fn moonlight_args(t: &Target) -> Option<Vec<String>> {
    (clean_arg(&t.address) && clean_arg(&t.app_name)).then(|| vec!["stream".into(), with_port(&t.address, t.port), t.app_name.clone()])
}

/// The command line that runs the client app with those arguments.
pub fn command_line(os: &str, args: &[String]) -> String {
    let prog = match os {
        "windows" => "& 'C:\\Program Files\\Moonlight Game Streaming\\Moonlight.exe'",
        "mac" => "/Applications/Moonlight.app/Contents/MacOS/Moonlight",
        _ => "moonlight",
    };
    std::iter::once(prog.to_owned()).chain(args.iter().map(|a| quoted(os, a))).collect::<Vec<_>>().join(" ")
}

fn steps_method(t: &Target) -> Method {
    Method {
        kind: "steps".into(),
        label: "Open it in Moonlight yourself".into(),
        steps: vec!["Open the Moonlight app.".into(), format!("Choose {}.", t.rig_name), format!("Choose {}.", t.app_name)],
        ..Method::default()
    }
}

/// What really works on this device, best first. Playing in the page comes first wherever a device can run it.
pub fn plan(d: &Device, t: &Target, in_page: bool) -> Vec<Method> {
    let mut out = Vec::new();
    if in_page && d.os != "tvos" {
        out.push(Method { kind: "client".into(), label: "Play here".into(), one_click: true, ..Method::default() });
    }
    // Away from home with no VPN address: the client app has nothing it could connect to.
    if t.away && t.address.is_empty() {
        return out;
    }
    if !t.address.is_empty() {
        let args = moonlight_args(t);
        if d.client == "desktop" && args.is_some() {
            out.push(Method {
                kind: "command".into(),
                label: "Open in Moonlight".into(),
                one_click: true,
                args: args.clone().unwrap_or_default(),
                ..Method::default()
            });
        } else if d.client == "android" && !t.uuid.is_empty() {
            out.push(Method {
                kind: "intent".into(),
                label: "Open in Moonlight".into(),
                one_click: true,
                package: ANDROID_PACKAGE.into(),
                activity: ANDROID_ACTIVITY.into(),
                extras: [("UUID".into(), t.uuid.clone()), ("AppId".into(), t.app_id.to_string()), ("AppName".into(), t.app_name.clone())]
                    .into(),
                note: "Moonlight has to know this PC already: pair it once inside Moonlight.".into(),
                ..Method::default()
            });
        }
        // A browser can't start the client app, which has no link scheme on any platform. On a
        // computer it can at least offer the line that does it.
        if d.client == "browser"
            && ["windows", "mac", "linux"].contains(&d.os.as_str())
            && let Some(args) = args
        {
            out.push(Method {
                kind: "command".into(),
                label: "Copy the Moonlight command".into(),
                text: command_line(&d.os, &args),
                args,
                note: "Browsers can't open Moonlight by themselves. Paste this in a terminal, or open Moonlight and choose the game."
                    .into(),
                ..Method::default()
            });
        }
    }
    out.push(steps_method(t));
    out
}

/// How a device pairs with a PC the first time, in words for that device.
pub fn setup_steps(rig_name: &str, address: &str, port: u16) -> Vec<String> {
    let at = with_port(address, port);
    vec![
        "Install Moonlight on this device if it isn't there yet.".into(),
        format!(
            "Open Moonlight. {rig_name} should appear by itself on your home network. If it doesn't, add a PC by address and type {at}."
        ),
        format!("Choose {rig_name}. Moonlight shows a four-digit PIN."),
        "Ask whoever runs this server to type that PIN in Settings, Game PCs, or type it yourself in Sunshine on that PC.".into(),
    ]
}
