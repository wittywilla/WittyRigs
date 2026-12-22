# Porting WittyRigs to Rust (0.10.0-alpha, module API 7)

Every Go file, `module.json`, `integration.json` and `sdui.json` are gone. The module is one Rust crate (`crates/wittyrigs`) over the SDK, the shared `wittycouch-gamestream` crate and WittyCouch's relay (`wittycouch::relay`, `wittycouch::play`). The one view (`play`, the in-page player) is built by esbuild into `web/dist/play`; everything else is SDUI 9 screens.

## Decisions

- One library of kind `rig` per PC, held through `library.write`; games are items `rig://<rig>/<app>` with fields `wittyrigs.rig` and `wittyrigs.app`, tag "Plays on <PC>" and the art put as the item's poster (`putItemPicture`, kind `poster`) when its hash changes.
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
- Sources have no per-device information, so the game page takes `mode` and `os` as source parameters, and the PC page has one games grid for pages that play and one for the rest, each shown by `when.platform`.
- SDUI 9 at this SDK rev has no `live` section (a card drawn again by itself), a `showIf` that hides a control only by another control's value (so the internet switch, which depends on the address typed, is always shown) and no way for a form to send an empty control as "clear": the commands say what an empty one means.

## WittyCouch change

`wittycouch` also builds as a library exposing `relay` and `play`; `#[cfg(test)]` was removed from `Session::counts` and the `frame` helper (commit 5a767db on rust-0.10).

The stream's UDP port is the SDK's grant: `witty.json` asks `network.listen.lan` for one UDP port (46801, apart from WittyCouch's so both can run), and `settings_of` reads what the host granted with `Grants::port("network.listen.lan", Udp)`, an `Option<u16>`. `Some(p)` is UDP on `p`. `None` (no grant, a refused one, another capability, or TCP only) means games can't play in the page: no UDP socket is bound, the play plan and the games' rows leave out "play in the page" and keep the other ways (Moonlight, starting it on the PC), a direct start answers a 409 problem with code `udp-not-granted` ("Playing in the page isn't allowed on this server"), and the module logs once under its `streams` log topic that games can't play in the page. The server enforces port grants deny-by-default, so there is no any-free-port fallback. Tests: `the_media_plan_is_the_udp_grant_or_none`, `with_no_udp_grant_a_game_does_not_play_in_the_page_and_says_why`. There is no `udpPort` setting.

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
| RIG-020 | done | a_stream_starts_as_asked_and_is_its_persons_own_to_see_and_end, streams_are_kept_to_the_limit_and_to_a_pc_that_trusts_this_server, only_a_pc_on_the_internet_is_remote | The relay's launcher is a public seam (`wittycouch::relay::Launcher`, `HostStream`), so the tests give it a small fake of their own over the fake PC. A browser's successful answer is proven by WittyCouch's relay tests. |
| RIG-021 | done | a_stream_starts_as_asked_and_is_its_persons_own_to_see_and_end, streams_are_kept_to_the_limit_and_to_a_pc_that_trusts_this_server, only_a_pc_on_the_internet_is_remote | size and rate come from the fake stream's events |
| RIG-022 | done | a_stream_starts_as_asked_and_is_its_persons_own_to_see_and_end, streams_are_kept_to_the_limit_and_to_a_pc_that_trusts_this_server, only_a_pc_on_the_internet_is_remote | 404 for another account, 502 for a bad offer, 400 past 256 KB; a real offer and answer: WittyCouch's `a_viewer_gets_media_and_sends_input` |
| RIG-023 | done | a_stream_starts_as_asked_and_is_its_persons_own_to_see_and_end, streams_are_kept_to_the_limit_and_to_a_pc_that_trusts_this_server, only_a_pc_on_the_internet_is_remote | ending leaves the game running; `quit` ends it on the PC |
| RIG-024 | done | an_account_that_is_deleted_loses_its_streams_and_only_its_own | the host's `user.deleted` event names `user` |
| RIG-025 | done | sunshine_is_found_where_its_installers_put_it; the local state is not tested against a fake |  |
| RIG-026 | done | sunshine_is_found_where_its_installers_put_it; the local state is not tested against a fake |  |
| RIG-027 | done | sunshine_is_found_where_its_installers_put_it; the local state is not tested against a fake |  |
| RIG-028 | done | this_servers_own_sunshine_is_off_until_an_administrator_says_so | the licence is asked about before it is turned on (`confirm`) |
| RIG-032 | done | this_servers_own_sunshine_is_off_until_an_administrator_says_so |  |
| RIG-029 | done | the_list_of_pcs_says_how_each_is_and_who_may_see_it |  |
| RIG-030 | done | a_pcs_card_has_what_can_be_done_to_it_now_and_only_by_who_may, the_apps_and_the_games_grid_are_each_what_they_should_be |  |
| RIG-031 | done | pcs_found_on_the_network_are_offered_to_administrators_alone |  |
| RIG-033 | done | scripts/test-web.mjs (pages, sources, views exist), witty check --strict |  |
| RIG-034 | done | scripts/test-web.mjs (pages, sources, views exist), witty check --strict |  |
| RIG-035 | done | scripts/test-web.mjs (pages, sources, views exist), witty check --strict |  |
| RIG-036 | partial | witty check --strict | pages cannot match a module-declared library kind (SDK gap), so item actions (Play, Ways to play) and a library action (Game PC) stand in; layout may differ |
| RIG-037 | partial | witty check --strict | pages cannot match a module-declared library kind (SDK gap), so item actions (Play, Ways to play) and a library action (Game PC) stand in; layout may differ |
| RIG-038 | done | the_forms_hold_the_controls_their_commands_take, every_page_asks_sources_that_exist_and_has_something_to_select, witty check --strict | adding by address, changing a PC (name, address, address away from home, hardware address), pairing a Moonlight app with its PIN, pairing, reading again, removing and the apps' switches are screens (`wittyrigs-add`, `-edit`, `-device`, `-rig`). The web page for managing is gone. A form sends every control, so an empty address or hardware address means 'as it is' and an empty away address clears it |
| RIG-039 | done | this_servers_own_sunshine_is_off_until_an_administrator_says_so, witty check --strict | turning it on asks first with the GPL-3.0 note; the licence row opens the project; the page shows running state and the PC |
| RIG-040 | done | settings_are_kept_to_their_ranges, scripts/test-web.mjs |  |
| RIG-041 | done | settings_are_kept_to_their_ranges, scripts/test-web.mjs |  |
| RIG-042 | done | settings_are_kept_to_their_ranges, scripts/test-web.mjs |  |
| RIG-043 | done | settings_are_kept_to_their_ranges, scripts/test-web.mjs |  |
| RIG-044 | partial | WittyCouch's `web/player/tests/*.test.mjs`, `tests/host.test.mjs`, `scripts/test-web.mjs` | the player is WittyCouch's, built from the same commit as the crates; never run in a browser here |
| RIG-045 | partial | WittyCouch's `web/player/tests/*.test.mjs`, `tests/host.test.mjs`, `scripts/test-web.mjs` | the player is WittyCouch's, built from the same commit as the crates; never run in a browser here |
| RIG-046 | partial | WittyCouch's `web/player/tests/*.test.mjs`, `tests/host.test.mjs`, `scripts/test-web.mjs` | the player is WittyCouch's, built from the same commit as the crates; never run in a browser here |
| RIG-047 | partial | WittyCouch's `web/player/tests/*.test.mjs`, `tests/host.test.mjs`, `scripts/test-web.mjs` | the player is WittyCouch's, built from the same commit as the crates; never run in a browser here |
| RIG-048 | partial | WittyCouch's `web/player/tests/*.test.mjs`, `tests/host.test.mjs`, `scripts/test-web.mjs` | the player is WittyCouch's, built from the same commit as the crates; never run in a browser here |
| RIG-049 | partial | WittyCouch's `web/player/tests/*.test.mjs`, `tests/host.test.mjs`, `scripts/test-web.mjs` | the player is WittyCouch's, built from the same commit as the crates; never run in a browser here |
| RIG-050 | partial | WittyCouch's `web/player/tests/*.test.mjs`, `tests/host.test.mjs`, `scripts/test-web.mjs` | the player is WittyCouch's, built from the same commit as the crates; never run in a browser here |
| RIG-051 | partial | the_ways_to_play_follow_the_device_and_never_leak_an_address_to_a_person_away, a_command_to_paste_is_quoted_for_its_shell_and_odd_names_get_none | OS-specific copy command and Android intent are in the play reply only; the game page shows rows |
| RIG-052 | partial | a_pcs_card_has_what_can_be_done_to_it_now_and_only_by_who_may, a_games_page_has_its_cover_its_pc_and_its_ways_to_play | the PC's card (state, running game, wake, end, pair) is on its page and on a game's page, found from the game. It is drawn again on 'Check again', not every 15 s or 4 s after a wake: SDUI 9 at this SDK rev has no `live` section |
| RIG-053 | done | a_pcs_card_has_what_can_be_done_to_it_now_and_only_by_who_may, the_list_of_pcs_says_how_each_is_and_who_may_see_it | one row per PC with state and running game; wake, end and pair rows for those who may |
| RIG-054 | done | the_apps_and_the_games_grid_are_each_what_they_should_be, every_page_asks_sources_that_exist_and_has_something_to_select | a Grid of game cards by title, each 'Plays on <PC>' with its cover; the count is the title's `{count}`; an empty one says its games appear once it is paired. Item art: a card's image is `/api/v2/pictures/<Item.pictures.poster>` with no size, and is left out when the item has no poster (tests `the_apps_and_the_games_grid_are_each_what_they_should_be`, `a_games_page_has_its_cover_its_pc_and_its_ways_to_play`) |
| RIG-055 | done | every_page_asks_sources_that_exist_and_has_something_to_select | the cards are focusable selectables, so a remote and a controller move and open them; the Dock's key legend draws the buttons of whatever is in hand. The prompts are the apps' own |
| RIG-056 | partial | a_games_page_has_its_cover_its_pc_and_its_ways_to_play | the game page opens with a Banner of its cover, name and PC. The tint from the cover and the cover's size for the screen are the renderer's: a module only gives the picture |
| RIG-057 | done | witty check --strict, scripts/test-web.mjs |  |
| RIG-058 | done | witty check --strict, scripts/test-web.mjs |  |
| RIG-059 | done | store tests via the integration tests; identity in app.rs | JSON file, atomic writes, no SQLite |
| RIG-060 | done | store tests via the integration tests; identity in app.rs | JSON file, atomic writes, no SQLite |
| RIG-061 | done | the_hosts_events_are_acted_on, a_library_deleted_on_the_server_takes_its_rig_and_art_is_kept_when_the_pc_cant_say | there is no `server.started` event in API 7: the check runs at first use (tested), and an empty answer takes nothing away |
| RIG-062 | done | uninstalling_takes_the_data_and_the_libraries_only_when_asked | `routes::uninstall` only chooses between `stop_all` and `remove_everything` by the host's `remove_data` |
| RIG-063 | done | rig_moved in rigs.rs | untested |
| RIG-064 | done | the_ways_to_play_follow_the_device_and_never_leak_an_address_to_a_person_away |  |
| RIG-065 | done | the_ways_to_play_follow_the_device_and_never_leak_an_address_to_a_person_away |  |
| RIG-066 | done | shared gamestream crate tests |  |
| RIG-067 | done | away_from_home_a_person_is_given_only_the_address_set_for_that | set on the PC's edit page; the 'away' flag still comes from the page (see RIG-018) |
| RIG-068 | done | shared relay (wittycouch), streams.rs | packet 1024 remote, 1392 local |
| RIG-069 | done | shared relay (wittycouch), streams.rs | packet 1024 remote, 1392 local |
| RIG-070 | done | App::busy, stop_all |  |
| RIG-071 | done | witty check --strict; CI workflows from witty workflows --force |  |
| RIG-072 | done | witty check --strict; CI workflows from witty workflows --force |  |

## Beyond Go

Things 0.10 does that the Go module never did. Tests are Rust (`cargo test`) or web (`npm test`).

| Row | Where | Test | Status |
|---|---|---|---|
| RIG-X01 one shared player | `package.json` depends on `@wittywilla/wittycouch` by the commit the crates are pinned at; `src/host.ts` names this module's routes; `src/view-play.tsx` calls `mountPlayer`. The copies of `Player.tsx`, `input.ts`, `host.ts`' helpers, `prefs.ts`, `witty.js` and `player.css` are deleted | `tests/host.test.mjs` (bundled with esbuild, since Node won't run TypeScript from `node_modules`), `scripts/test-web.mjs` (`the player is the one WittyCouch has, from the commit the crates are built from`: the crates, `package.json` and the lock name one commit, and no copy is kept); the player's own tests are WittyCouch's | done. Never run in a browser |
| RIG-X02 wake and play in one step | `streams.rs` (`start_stream_inner`, `waited_error`, `start_progress`, `start_cancel`), `rigs.rs` (`send_wake`), `routes.rs` (`GET` and `DELETE /start`), WittyCouch's `starts.rs` | `playing_on_a_sleeping_pc_wakes_it_waits_and_starts`, `a_pc_that_does_not_wake_in_time_is_given_up_on_with_a_message`, `a_start_that_is_waiting_for_a_pc_can_be_given_up`, `a_pc_that_cannot_be_woken_says_so_at_once` | done: as WittyCouch's COU-X02, with this module's own wake (which also works away from home, as this server is on the PC's network). Not run against a PC that really sleeps |
| RIG-X03 reconnect | the shared player's `session.ts` | WittyCouch's `session.test.mjs`; the relay's `a_new_viewer_takes_over` | done (as COU-X03) |
| RIG-X04 stats overlay, RIG-X05 automatic quality | the shared player's `stats.ts`, `quality.ts` | WittyCouch's `stats.test.mjs`, `quality.test.mjs` | done (as COU-X04 and COU-X05) |

## Windows

Not run on Windows here. Sunshine is looked for in `ProgramFiles`, `ProgramW6432`, `ProgramFiles(x86)` and the system drive's `Program Files`, tested with fake environments (`sunshine_is_found_where_its_installers_put_it`). Sockets use the SDK's `socket::address`. To check on Windows: `cargo test`, `npm test`, `witty check --strict`, then add a PC and play.

## Checks

`cargo fmt --check`, `cargo clippy --all-targets --all-features -- -D warnings`, `cargo test`, `witty check --strict`, `witty test`, `npm test`.
