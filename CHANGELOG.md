# Changelog

What changed in WittyRigs, newest first. What changed before it had a repository of its own is in the
[WittyMediaServer changelog](https://github.com/wittywilla/WittyMediaServer/blob/master/CHANGELOG.md).

## Unreleased

- **Game PCs says what it is for**, is shown at once while your network is still being searched, and its settings are in groups in plain words, with Automatic for the picture's size and rate.
- **Game PCs is in Settings**, and no longer in the main menu. The games on them are in their libraries as before.
- **Back no longer drops you out of a game.** The app's Back, a remote's Back and Esc open the game menu, and close it again. While a game is starting, they cancel the start.
- **The game menu works with a controller and a remote**, and opening it frees the mouse. From WittyCouch's player.
- **A library's games can be sorted** by name or by when they were added, either way round.
- **Play here is offered on every app that can show the player**, and a browser that can't is given a computer's ways to play, not a phone's.
- **The menu entry is "Game PCs"** like the page, the heading that repeated the title is gone, and an empty list offers an administrator **Add a PC**.
- **A game PC's library opens its own page**, and a game's page replaces the usual one, in place of the "Game PC" and "Ways to play" menu entries.
- **More ways to play on a game's page**: copy a streaming app's command, the steps, and first-time setup with the address to type.
- **A PC's card keeps itself current**: every 15 seconds, and every 4 after a wake-up.
- **Away from home is told by the server**, not by the page asking.
- **On WittyModule `sdk/witty-0.10` 0e5b989**, with WittyCouch's crates and player at 6f97c5b.
- **Play wakes a sleeping game PC.** Playing a game on a PC that doesn't answer sends the wake-up signal, shows "Waking the PC…" and then "Starting…", waits up to two minutes and starts the game, with Cancel. Before, it said the PC might be asleep.
- **A dropped connection joins the game again by itself**, with a visible state, and says clearly when it gave up and offers Try again.
- **Connection stats and automatic quality.** The game menu shows the picture size, frames a second, bitrate, round trip and packets lost; when the connection is poor for a while the bitrate and then the size step down, and back up when it is steady, never above what the person chose.
- **On WittyModule `sdk/witty-0.10` 3d84495.** Page commands answer with the SDK's typed `Answer` instead of a hand-built JSON map.
- **The player is WittyCouch's.** The page that plays the stream is built from WittyCouch's `web/player` at the commit the crates are pinned at, instead of a copy that had drifted. New routes `GET /start` and `DELETE /start` say what a game on its way is waiting for and give it up.

## 0.10.0-alpha.1

On WittyModule `sdk/witty-0.10` 3c0665c (SDUI phase 1): the page commands are `wittyrigs:<name>` (`wittyrigs:rig.add`), and every one is a `uiCommand` that answers 200 with an SDUI Answer: `refresh` where it used to say nothing, and an address or PIN that can't be used in `errors` so the form stays open. The server's module routes are at `/api/v2/modules/wittyrigs/…`.

Game PCs are managed in screens every app draws, not in a web page: adding a PC by its address, changing its name and addresses (with the address a streaming app uses away from home), and pairing a streaming app with its PIN are forms. A PC's page has a grid of its games' covers and a card of how it is, and a game's page opens with its cover and its PC's card.

The stream's UDP port is granted by the host, not a setting: the manifest asks `network.listen.lan` for one UDP port (46801) and the server gives it, moved if an administrator chose. The `udpPort` setting is gone.

Ported to module API 7, in Rust, for servers 0.10.0-alpha and newer. Each game PC is a library of its own on the server, and its games are that library's items, with their pictures; they follow the PC when its list is read again and go away with it. Pairing, waking and playing in a page use the same stream code as WittyCouch, built in, so there is no separate program to install. Data is kept in the module's own folder, with no database. The PC card, games grid and hero look of the 0.9 pages are gone: the server draws a library's pages now. What was kept by the 0.9 version is not carried over.

## 0.5.0

### What's new

- **Made for WittyMediaServer 0.9.** Module API 6, built with WittyModule 0.6.0, for servers 0.9.0-alpha to 0.9.x. Servers 0.8.x keep the 0.4.x line.

## 0.4.4

- **Nothing on the game PC pages slides under the top bar.** A backdrop, a section a link jumps to and the on-screen keyboard's side panel sit below the bar however tall it is, using the room the bar measures (`--bar-space`) instead of a fixed height. Older servers keep the old numbers.

## 0.4.3

- **Updated dependencies:** modernc.org/sqlite from 1.61.1 to 1.62.0.

## 0.4.2

- **A television says what its remote and controller can do.** In TV mode the game screen no longer tells you to click the picture or press Esc, and the game menu says to hold Start, Back and both shoulders, without the computer's key combination.
- **Button hints follow TV mode:** with the server's TV mode on, the hints show the remote's OK and Back instead of a keyboard's keys.

## Developer notes for 0.4.2

- `onTv()` (the server's `html.tv-mode`) gates the keyboard and mouse hint and the menu's key combination in `web/Player.tsx`; `isTV()` in `web/prompts.tsx` also counts TV mode, so prompts use `REMOTE` caps (docs/TV-MODE.md).

## 0.4.1

- The README's pictures are retaken from WittyMediaServer 0.8.0-alpha.

## 0.4.0

- Built on WittyModule 0.5.4 and module API 5; its workflows use WittyModule 0.5.4.
- **Module API 5: WittyRigs owns its whole feature.** Game rigs (gaming PCs shared as games libraries: adding, pairing, waking, their games, starting one on the PC, a PIN for another device), this server's own game-streaming host, and playing a rig's game in the page, all moved out of WittyMediaServer. Its service answers its own routes at `/api/v2/modules/wittyrigs/...` (`integration.json`), keeps its rigs in a SQLite database of its own (it starts empty: nothing is read from the server's old tables), and makes each rig's library and games through the host API. Needs WittyModule 0.5.4 and a server of module API 5.
- Its screens on every app, TV included: SDUI pages for the Game PCs a person can see, one PC (wake it, end what's running, start a game to resume in a streaming app; for an administrator pairing with its PIN, which apps show, reading its games again, removing it), PCs found on the network to add, and this server's own game-streaming host. Every row runs one of its own commands.
- Its web part (built by WittyModule's `kit/web` builder): a rig's library, a game's page and the player in the page, and Settings' Game rigs and WittyRigs sections.
- Settings for streams in a page (streams at once, UDP port, public address, STUN) are its own, in every app's Settings, Modules.
- Requires WittyCouch (its protocol code, and WittyCouch Host) and WittyPlay.

- **Module API 4:** carries `sdui.json`, its theme scope (the games accent), and needs WittyMediaServer 0.8.0-alpha or later. It adds no pages of its own: its screens are the server's.
- Finds an installed game-streaming host where its installers put it on Windows, Linux (the package and the Flatpak), FreeBSD and macOS (Homebrew too). The server starts this helper with no PATH or ProgramFiles, so before, it only ever found the macOS app.
- Fits servers up to 0.8.x, so WittyMediaServer 0.8.0-alpha accepts it; it was limited to 0.6.x.
- A helper, `wittyrigs-module`, is now how a server reaches WittyRigs, with no copy compiled in.
- WittyRigs is now a project of its own, developed and released from this repository.
