// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors

//! Finding the Sunshine installed on this server's own machine. WittyRigs doesn't include any of
//! Sunshine's code: it only looks for it, and offers its games as a library when an administrator
//! asks.

use std::path::Path;

/// Sunshine's own licence, read from its repository.
pub const LICENSE: &str = "GPL-3.0";
/// Its project.
pub const SOURCE: &str = "https://github.com/LizardByte/Sunshine";

/// Where Sunshine's installers put it on a system, in the order to look. `getenv` gives what the
/// server's environment says, which for a module has no `PATH` or `ProgramFiles` at all.
pub fn places(os: &str, getenv: &dyn Fn(&str) -> String) -> Vec<String> {
    let mut out = Vec::new();
    match os {
        "windows" => {
            let mut roots: Vec<String> =
                ["ProgramFiles", "ProgramW6432", "ProgramFiles(x86)"].iter().map(|k| getenv(k)).filter(|v| !v.is_empty()).collect();
            let root = getenv("SystemRoot");
            let drive = if root.len() >= 2 && root.as_bytes()[1] == b':' { root[..2].to_owned() } else { "C:".to_owned() };
            roots.push(format!("{drive}\\Program Files"));
            roots.push(format!("{drive}\\Program Files (x86)"));
            for r in roots {
                out.push(format!("{}\\Sunshine\\sunshine.exe", r.trim_end_matches(['\\', '/'])));
            }
        }
        "macos" | "darwin" => {
            out = ["/Applications/Sunshine.app/Contents/MacOS/sunshine", "/opt/homebrew/bin/sunshine", "/usr/local/bin/sunshine"]
                .map(String::from)
                .to_vec();
        }
        _ => {
            out = [
                "/usr/bin/sunshine",
                "/usr/local/bin/sunshine",
                "/opt/sunshine/sunshine",
                // The Flatpak, installed for everyone or for this account.
                "/var/lib/flatpak/exports/bin/dev.lizardbyte.app.Sunshine",
            ]
            .map(String::from)
            .to_vec();
            let home = getenv("HOME");
            if !home.is_empty() {
                out.push(format!("{home}/.local/share/flatpak/exports/bin/dev.lizardbyte.app.Sunshine"));
            }
        }
    }
    out
}

/// The first of the usual places that has it, then the `PATH`, else nothing (an empty string).
pub fn find_with(
    os: &str,
    getenv: &dyn Fn(&str) -> String,
    exists: &dyn Fn(&str) -> bool,
    look_path: &dyn Fn(&str) -> Option<String>,
) -> String {
    places(os, getenv).into_iter().find(|p| exists(p)).or_else(|| look_path("sunshine")).unwrap_or_default()
}

fn is_file(p: &str) -> bool {
    Path::new(p).is_file()
}

fn on_path(name: &str) -> Option<String> {
    let path = std::env::var_os("PATH")?;
    std::env::split_paths(&path)
        .flat_map(|d| [d.join(name), d.join(format!("{name}.exe"))])
        .find(|p| p.is_file())
        .map(|p| p.to_string_lossy().into_owned())
}

/// Where Sunshine is on this machine, or an empty string.
pub fn find() -> String {
    let os = std::env::consts::OS;
    find_with(os, &|k| std::env::var(k).unwrap_or_default(), &is_file, &on_path)
}
