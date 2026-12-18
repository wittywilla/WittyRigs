# Porting WittyRigs to Rust (0.10.0-alpha, module API 7)

Every Go file, `module.json`, `integration.json` and `sdui.json` are gone. The module is one Rust crate (`crates/wittyrigs`) over the SDK, the shared `wittycouch-gamestream` crate and WittyCouch's relay (`wittycouch::relay`, `wittycouch::play`). Views are built by esbuild into `web/dist/{play,manage}`.

## Decisions

- One library of kind `rig` per PC, held through `library.write`; games are items `rig://<rig>/<app>` with fields `wittyrigs.rig` and `wittyrigs.app`, tag "Plays on <PC>" and the art put as the primary image when its hash changes.
- Who sees a PC: administrators always, anyone else when `list_items` for that person finds a game in its library, so the server's own rules (Kids and limits) decide.
- Data is `wittyrigs.json` (atomic writes) and an `identity/` folder in the module data folder. No SQLite.
- `PUT /rigs/{id}/apps/{app}` became `POST /rigs/{id}/apps` with `{app, shown}`, as a screens command fills one path parameter.
- Pages cannot match a module-declared library kind, so `extends.actions` give "Play", "Ways to play" and "Game PC" on `rig` libraries and games.
- Nothing polls when nothing is open; a PC's games are read again only when a person lists PCs and the last read is over 10 minutes old.
- Messages never carry addresses; only administrators' views and the play reply hold them.

## SDK gaps

- No `server.started` event: reconcile at first use and on `library.removed`.
- The request context says nothing about being away from home or which address reached the server, so `away` is a body flag on `POST /games/{id}/play`.
- `match.libraryKind` accepts only built-in kinds, so a held `rig` library cannot take over its own library page.
- Sources have no per-device information, so the game page takes `mode` and `os` as source parameters.

## WittyCouch change

`wittycouch` also builds as a library exposing `relay` and `play`; `#[cfg(test)]` was removed from `Session::counts` and the `frame` helper (commit 5a767db on rust-0.10).

The stream's UDP port is the SDK's grant: `witty.json` asks `network.listen.lan` for one UDP port (46801, apart from WittyCouch's so both can run), `settings_of` reads what the host granted and `wittycouch::relay::net::media_port` picks it. There is no `udpPort` setting.

## Rows

| Row | Status | Proof | Note |
|---|---|---|---|
| RIG-001 | done | a_rig_from_adding_to_a_library_of_games |  |
| RIG-002 | done | addresses_are_checked_and_secrets_stay_home (add) / find path via sources | 409 while searching; tested only through the fake PC list |
| RIG-003 | done | a_rig_from_adding_to_a_library_of_games, addresses_are_checked_and_secrets_stay_home |  |
| RIG-004 | done | showing_an_app_adds_its_game_and_removing_the_rig_removes_the_library (rename) | address/MAC edits not covered by a test |
| RIG-005 | done | showing_an_app_adds_its_game_and_removing_the_rig_removes_the_library |  |
| RIG-006 | done | a_rig_from_adding_to_a_library_of_games (pairing) | failure messages not each tested |
| RIG-007 | done | a_rig_from_adding_to_a_library_of_games (pairing) | failure messages not each tested |
| RIG-008 | partial | addresses_are_checked_and_secrets_stay_home | refusal path tested; a successful device PIN against the fake is not |
| RIG-009 | done | a_library_deleted_on_the_server_takes_its_rig_and_art_is_kept_when_the_pc_cant_say | 10-minute timing not tested |
| RIG-010 | done | a_library_deleted_on_the_server_takes_its_rig_and_art_is_kept_when_the_pc_cant_say | 10-minute timing not tested |
| RIG-011 | done | desktop_like_apps_are_told_by_whole_words, a_rig_from_adding_to_a_library_of_games |  |
| RIG-012 | partial | a_library_deleted_on_the_server_takes_its_rig_and_art_is_kept_when_the_pc_cant_say | image put/dedupe logic is in apps.rs; the fake host counts images but no test asserts them |
| RIG-013 | done | a_rig_from_adding_to_a_library_of_games |  |
| RIG-014 | done | showing_an_app_adds_its_game_and_removing_the_rig_removes_the_library | route is now POST /rigs/{id}/apps with {app, shown}: a command has one path parameter |
| RIG-015 | done | showing_an_app_adds_its_game_and_removing_the_rig_removes_the_library | route is now POST /rigs/{id}/apps with {app, shown}: a command has one path parameter |
| RIG-016 | done | the_ways_to_play_follow_the_device_and_never_leak_an_address_to_a_person_away (quit); wake refusal paths not tested |  |
| RIG-017 | done | the_ways_to_play_follow_the_device_and_never_leak_an_address_to_a_person_away (quit); wake refusal paths not tested |  |
| RIG-018 | partial | the_ways_to_play_follow_the_device_and_never_leak_an_address_to_a_person_away | a per-request away flag stands in for the request context's missing away information |
| RIG-019 | done | the_ways_to_play_follow_the_device_and_never_leak_an_address_to_a_person_away |  |
| RIG-020 | partial | none (needs the relay's own fake launcher; the relay is tested in WittyCouch) | streams are linked from wittycouch::relay; not exercised end to end here |
| RIG-021 | partial | none (needs the relay's own fake launcher; the relay is tested in WittyCouch) | streams are linked from wittycouch::relay; not exercised end to end here |
| RIG-022 | partial | none (needs the relay's own fake launcher; the relay is tested in WittyCouch) | streams are linked from wittycouch::relay; not exercised end to end here |
| RIG-023 | partial | none (needs the relay's own fake launcher; the relay is tested in WittyCouch) | streams are linked from wittycouch::relay; not exercised end to end here |
| RIG-024 | partial | none | user.deleted handler ends streams; untested |
| RIG-025 | done | sunshine_is_found_where_its_installers_put_it; the local state is not tested against a fake |  |
| RIG-026 | done | sunshine_is_found_where_its_installers_put_it; the local state is not tested against a fake |  |
| RIG-027 | done | sunshine_is_found_where_its_installers_put_it; the local state is not tested against a fake |  |
| RIG-028 | partial | none | sdui rows built in sources.rs; not asserted |
| RIG-032 | partial | none | sdui rows built in sources.rs; not asserted |
| RIG-029 | partial | screens_run_commands_the_routes_have, scripts/test-web.mjs | source names and commands pinned; row contents not asserted |
| RIG-030 | partial | screens_run_commands_the_routes_have, scripts/test-web.mjs | source names and commands pinned; row contents not asserted |
| RIG-031 | partial | screens_run_commands_the_routes_have, scripts/test-web.mjs | source names and commands pinned; row contents not asserted |
| RIG-033 | done | scripts/test-web.mjs (pages, sources, views exist), witty check --strict |  |
| RIG-034 | done | scripts/test-web.mjs (pages, sources, views exist), witty check --strict |  |
| RIG-035 | done | scripts/test-web.mjs (pages, sources, views exist), witty check --strict |  |
| RIG-036 | partial | witty check --strict | pages cannot match a module-declared library kind (SDK gap), so item actions (Play, Ways to play) and a library action (Game PC) stand in; layout may differ |
| RIG-037 | partial | witty check --strict | pages cannot match a module-declared library kind (SDK gap), so item actions (Play, Ways to play) and a library action (Game PC) stand in; layout may differ |
| RIG-038 | partial | scripts/test-web.mjs | the manage view and the local page replace the settings pages; no ask-first GPL dialog, the licence is shown in the page |
| RIG-039 | partial | scripts/test-web.mjs | the manage view and the local page replace the settings pages; no ask-first GPL dialog, the licence is shown in the page |
| RIG-040 | done | settings_are_kept_to_their_ranges, scripts/test-web.mjs |  |
| RIG-041 | done | settings_are_kept_to_their_ranges, scripts/test-web.mjs |  |
| RIG-042 | done | settings_are_kept_to_their_ranges, scripts/test-web.mjs |  |
| RIG-043 | done | settings_are_kept_to_their_ranges, scripts/test-web.mjs |  |
| RIG-044 | partial | tests/input.test.mjs, tests/prefs.test.mjs | player copied from the shared player; never run in a browser here |
| RIG-045 | partial | tests/input.test.mjs, tests/prefs.test.mjs | player copied from the shared player; never run in a browser here |
| RIG-046 | partial | tests/input.test.mjs, tests/prefs.test.mjs | player copied from the shared player; never run in a browser here |
| RIG-047 | partial | tests/input.test.mjs, tests/prefs.test.mjs | player copied from the shared player; never run in a browser here |
| RIG-048 | partial | tests/input.test.mjs, tests/prefs.test.mjs | player copied from the shared player; never run in a browser here |
| RIG-049 | partial | tests/input.test.mjs, tests/prefs.test.mjs | player copied from the shared player; never run in a browser here |
| RIG-050 | partial | tests/input.test.mjs, tests/prefs.test.mjs | player copied from the shared player; never run in a browser here |
| RIG-051 | partial | the_ways_to_play_follow_the_device_and_never_leak_an_address_to_a_person_away, a_command_to_paste_is_quoted_for_its_shell_and_odd_names_get_none | OS-specific copy command and Android intent are in the play reply only; the game page shows rows |
| RIG-052 | not ported | - | the host draws library and game pages for held libraries; the PC card, hero look and grid are not rebuilt (looks may change) |
| RIG-053 | not ported | - | the host draws library and game pages for held libraries; the PC card, hero look and grid are not rebuilt (looks may change) |
| RIG-054 | not ported | - | the host draws library and game pages for held libraries; the PC card, hero look and grid are not rebuilt (looks may change) |
| RIG-055 | not ported | - | the host draws library and game pages for held libraries; the PC card, hero look and grid are not rebuilt (looks may change) |
| RIG-056 | not ported | - | the host draws library and game pages for held libraries; the PC card, hero look and grid are not rebuilt (looks may change) |
| RIG-057 | done | witty check --strict, scripts/test-web.mjs |  |
| RIG-058 | done | witty check --strict, scripts/test-web.mjs |  |
| RIG-059 | done | store tests via the integration tests; identity in app.rs | JSON file, atomic writes, no SQLite |
| RIG-060 | done | store tests via the integration tests; identity in app.rs | JSON file, atomic writes, no SQLite |
| RIG-061 | partial | a_library_deleted_on_the_server_takes_its_rig_and_art_is_kept_when_the_pc_cant_say | there is no server.started event in API 7: reconcile runs at first use |
| RIG-062 | partial | none | uninstall deletes libraries and the folder; untested |
| RIG-063 | done | rig_moved in rigs.rs | untested |
| RIG-064 | done | the_ways_to_play_follow_the_device_and_never_leak_an_address_to_a_person_away |  |
| RIG-065 | done | the_ways_to_play_follow_the_device_and_never_leak_an_address_to_a_person_away |  |
| RIG-066 | done | shared gamestream crate tests |  |
| RIG-067 | partial | - | remoteAddress stored and used; away detection is a request flag (SDK gap) |
| RIG-068 | done | shared relay (wittycouch), streams.rs | packet 1024 remote, 1392 local |
| RIG-069 | done | shared relay (wittycouch), streams.rs | packet 1024 remote, 1392 local |
| RIG-070 | done | App::busy, stop_all |  |
| RIG-071 | done | witty check --strict; CI workflows from witty workflows --force |  |
| RIG-072 | done | witty check --strict; CI workflows from witty workflows --force |  |

## Windows

Not run on Windows here. Sunshine is looked for in `ProgramFiles`, `ProgramW6432`, `ProgramFiles(x86)` and the system drive's `Program Files`, tested with fake environments (`sunshine_is_found_where_its_installers_put_it`). Sockets use the SDK's `socket::address`. To check on Windows: `cargo test`, `npm test`, `witty check --strict`, then add a PC and play.

## Checks

`cargo fmt --check`, `cargo clippy --all-targets --all-features -- -D warnings`, `cargo test`, `witty check --strict`, `witty test`, `npm test`.
