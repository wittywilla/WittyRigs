# WittyRigs

Gaming PCs running Sunshine as games libraries of a WittyMediaServer, and the advanced option of hosting demanding PC games on your server's own hardware. To play on a PC of your own that isn't shared with the server's people, a friend's included, use [WittyCouch](https://github.com/wittywilla/WittyCouch).

It's a module of [WittyMediaServer](https://github.com/wittywilla/WittyMediaServer) ([wittymediaserver.com](https://wittymediaserver.com)).

It isn't part of, or made by, the Sunshine project.

<!-- pictures -->

![The WittyRigs page in Settings](docs/images/settings-wittyrigs.webp)

<sub>Settings, WittyRigs, in WittyMediaServer.</sub>

![The Game PCs page in Settings](docs/images/settings-couch.webp)

<sub>Settings, Game PCs, on a server with none added yet.</sub>

<!-- /pictures -->

## What it does

- **Game rigs.** An administrator adds a gaming PC running Sunshine (found on the network, or by its address) and pairs it once with a PIN. Its games become a games library on the server, so every access rule applies to them: library limits, age limits, and single games given to a Kids profile. A person plays one in the page, in the Moonlight app, or starts it on the PC to pick up with Resume (an Apple TV, say). It wakes a sleeping PC, ends what's running, and follows a PC to a new address.
- **This server's own Sunshine.** Off until an administrator turns it on: it finds a separately installed Sunshine on the server's machine, in the usual places on Windows, macOS and Linux, and on the `PATH`, and offers its games as a library.

It's a module of module API 6, and it [owns its whole feature](https://github.com/wittywilla/WittyMediaServer/blob/v0.9.0-alpha/docs/MODULES-API6.md). Its service answers its own routes at `/api/v2/modules/wittyrigs/...` (`integration.json`), keeps its rigs in a database of its own, and asks the server only for what the server has: the libraries and items that hold each rig's games, who may see them, and the Moonlight host program. Its web part draws its screens in the browser, and its `sdui.json` pages (Game PCs, one PC, this server's Sunshine) are what every app draws, the Apple TV and Android TV apps included, with a remote: nothing on them needs typing.

No games come with it, and you're responsible for what you host and who you let play it. How to use it is in **Help** inside WittyMediaServer: see Game PCs.

## How to get it

An admin adds it from the module store inside WittyMediaServer: **Settings → Module store**, then **Browse**, then **Install** beside WittyRigs. This version is written in Rust for module API 7, for WittyMediaServer 0.10.0-alpha and later; servers 0.9.x keep the 0.5.x line.

Each PC is a library of its own on the server, and its games are that library's items. Playing in a page goes through the same stream code as WittyCouch, built into this module.

## What it needs

- Sunshine, which you install yourself on the server.
- A graphics card and PC games on that machine.

It's built on [WittyModule](https://github.com/wittywilla/WittyModule) and written in Rust, with the stream code of [WittyCouch](https://github.com/wittywilla/WittyCouch) and [WittyCouchHost](https://github.com/wittywilla/WittyCouchHost) linked in. What became what, and which tests prove it: [docs/RUST-PORT.md](docs/RUST-PORT.md).

## Platforms

A program is built for each system below, and the server uses the right one.

| System | Where it stands |
|---|---|
| Linux | CI runs its checks and tests. It hasn't hosted a real game |
| Windows | CI runs its checks and tests. Not run with a real PC |
| macOS | CI runs its checks and tests. Not run with a real PC |

## Building and testing

You need Rust 1.95 or newer, Node.js, and the `witty` program from [WittyModule](https://github.com/wittywilla/WittyModule).

```bash
npm install
npm test
cargo fmt --check
cargo clippy --all-targets --all-features -- -D warnings
cargo test
witty check --strict
witty test
```

## Licence

GNU Affero General Public License v3.0 (or later): see [LICENSE](LICENSE) and [NOTICE](NOTICE). If you redistribute it or build on it, please keep the NOTICE attribution. It contains no Sunshine code. Sunshine is GPL-3.0 and stays a separate program, which this only looks for. Each release archive carries a `THIRD-PARTY-NOTICES.txt` for what its programs link.


## Releasing

`witty bump` raises the version everywhere it is written. The Release workflow (`.github/workflows/release.yml`, written by `witty workflows`) builds the program for every system, signs the checksum list and publishes a release. Nothing is tagged or published without an explicit go-ahead.

<!-- witty -->
## Releases

A `v<version>` tag that matches `witty.json` builds the packages, signs them and publishes a release
(`.github/workflows/release.yml`). The *withdraw* workflow on the *Actions* tab takes a version back.
<!-- /witty -->

## Legal

WittyRigs is an independent open-source project. It isn't associated with, sponsored by or endorsed by
the Sunshine or Moonlight projects, or any game publisher. Sunshine is a separate program you install
yourself, under its own license, and no games come with this. You're responsible for what you host and
who you let play it. Any third-party names here only describe what it works with, and belong to their
owners. It's provided “as is”, with no warranty; see [LICENSE](LICENSE). Local law applies to how you use
it. This isn't legal advice.
