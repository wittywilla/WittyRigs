// SPDX-License-Identifier: AGPL-3.0-or-later
//
// WittyRigs - Game PCs running a game-streaming host as games libraries of a WittyMediaServer.
// Copyright (C) 2026 WittyWilla and contributors
//
// This program is free software: you can redistribute it and/or modify
// it under the terms of the GNU Affero General Public License as published
// by the Free Software Foundation, either version 3 of the License, or
// (at your option) any later version.
//
// This program is distributed in the hope that it will be useful,
// but WITHOUT ANY WARRANTY; without even the implied warranty of
// MERCHANTABILITY or FITNESS FOR A PARTICULAR PURPOSE. See the
// GNU Affero General Public License for more details.
//
// You should have received a copy of the GNU Affero General Public License
// along with this program. If not, see <https://www.gnu.org/licenses/>.

//! WittyRigs, a module for WittyMediaServer (module API 7): gaming PCs running a game-streaming host as games
//! libraries the server holds, with their games as items, and this server's own game-streaming host as one
//! more. A person plays a game in the page (the stream is `wittycouch`'s relay, linked in), starts
//! it on the PC to pick up in Moonlight, or opens Moonlight by hand. The page that needs a
//! browser is the module's view (`play`); the rest are screens (screens.json), drawn
//! by every app from the sources and commands here.

mod app;
mod apps;
mod commands;
mod fail;
mod library;
mod local;
mod rigs;
mod routes;
mod settings;
mod sources;
mod store;
mod streams;
mod sunshine;
#[cfg(test)]
mod tests;
mod ways;

// One thread is enough for work that is mostly waiting, and it keeps the module small.
#[tokio::main(flavor = "current_thread")]
async fn main() -> std::process::ExitCode {
    let src = |name: &'static str| move |cx, req| routes::source(cx, name, req);
    let cmd = |name: &'static str| move |cx, req| commands::run(cx, name, req);
    let m = witty::Module::new()
        .routes(routes::router())
        .busy(routes::busy)
        .event(witty::events::USER_DELETED, routes::user_deleted)
        .event(witty::events::LIBRARY_REMOVED, routes::library_removed)
        .uninstall(routes::uninstall)
        .feature("games.sharedpcs", "list", |cx, _| routes::shared_games(cx));
    let m = sources::ALL.into_iter().fold(m, |m, name| m.source(name.strip_prefix("wittyrigs.").unwrap_or(name), src(name)));
    commands::NAMES.into_iter().fold(m, |m, name| m.command(name, cmd(name))).run().await
}
