// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors
// The pages of WittyRigs, checked without a browser:
//  - witty.json's views are the ones the build makes, in the folders they name, and each holds a page that
//    runs under a view's strict content rules: one module script, one stylesheet, no inline script or
//    style, and nothing loaded from outside;
//  - every route the pages call is one api.json documents, and the pages reach nothing but the bridge;
//  - the commands screens.json runs call routes api.json has, and the pages and views it names exist;
//  - the settings settings.json declares are the ones the module reads.
import { mkdtempSync, readFileSync, readdirSync, rmSync, statSync } from 'node:fs'
import { tmpdir } from 'node:os'
import { join, resolve } from 'node:path'
import { fileURLToPath } from 'node:url'
import { test } from 'node:test'
import assert from 'node:assert/strict'
import { buildViews, views } from './build.mjs'

const root = resolve(fileURLToPath(new URL('..', import.meta.url)))
const read = (f) => readFileSync(join(root, f), 'utf8')
const manifest = JSON.parse(read('witty.json'))
const api = JSON.parse(read('api.json'))
const screens = JSON.parse(read('screens.json'))
const sources = readdirSync(join(root, 'src')).filter((f) => /\.(tsx?|js)$/.test(f))
const operations = new Map()
for (const [path, item] of Object.entries(api.paths)) for (const [method, op] of Object.entries(item)) operations.set(op.operationId, { path, method, op })

test('witty.json declares the views the build makes, and the pages hold nothing a view may not load', async () => {
  assert.deepEqual(Object.keys(manifest.views).sort(), Object.keys(views).sort())
  const out = mkdtempSync(join(tmpdir(), 'wittyrigs-'))
  try {
    await buildViews(out)
    for (const [name, v] of Object.entries(manifest.views)) {
      assert.equal(v.root, `web/dist/${name}`)
      assert.equal(v.title, views[name].title)
      assert.equal(v.fallback, false, "apps without module views show the screens' own lists")
      assert.deepEqual(readdirSync(join(out, name)).sort(), ['app.css', 'app.js', 'index.html'])
      const html = readFileSync(join(out, name, 'index.html'), 'utf8')
      assert.deepEqual([...html.matchAll(/<script\b[^>]*>/g)].map((m) => m[0]), ['<script type="module" src="./app.js">'], 'one module script')
      assert.ok(!/<script[^>]*>\s*[^<\s]/.test(html), 'no inline script')
      assert.ok(!/<style|\sstyle=|\son\w+=/i.test(html), 'no inline style or handler')
      assert.ok(!/(?:src|href)=["']?(?:https?:)?\/\//.test(html), 'nothing from outside')
      const css = readFileSync(join(out, name, 'app.css'), 'utf8')
      assert.ok(!/url\(\s*["']?(?:https?:)?\/\//.test(css) && !/@import/.test(css), 'the stylesheet loads nothing from outside')
      console.log(`page size: ${(statSync(join(out, name, 'app.js')).size / 1024).toFixed(0)} KiB (reported, not a limit)`)
    }
    assert.deepEqual(manifest.views.play.features, ['fullscreen', 'pointer-lock', 'gamepad', 'autoplay'])
  } finally {
    rmSync(out, { recursive: true, force: true })
  }
})

test('the manifest says why for everything it asks, and holds the libraries', () => {
  for (const p of manifest.permissions) assert.ok(p.why.length > 20 && p.why.length <= 200, p.capability)
  assert.deepEqual(manifest.permissions.map((p) => p.capability), ['network', 'network.listen.lan', 'features.provide', 'data', 'library.read', 'library.write'])
  assert.equal(manifest.data.uninstall, 'ask')
  assert.equal(manifest.api, '7')
  assert.equal(manifest.processes.main.run, 'on-demand')
  assert.deepEqual(manifest.declares.libraryKinds.map((k) => k.id), ['rig'])
  assert.deepEqual(manifest.events.subscribe, [{ type: 'library.removed', wake: true }, { type: 'user.deleted', wake: true }])
})

test('every route the pages call is one api.json documents', () => {
  const used = new Set()
  for (const f of sources) for (const m of read(`src/${f}`).matchAll(/\.call(?:<[^()]*>)?\(\s*(?:'(\w+)'|OPS\.(\w+))/g)) used.add(m[1] ?? m[2])
  const ops = new Map([...read('src/host.ts').matchAll(/(\w+): '(rigs\w+)'/g)].map((m) => [m[1], m[2]]))
  const names = [...used].map((n) => ops.get(n) ?? n).sort()
  // The player's own are named in the host it is given, and called by the shared player's code.
  for (const m of read('src/host.ts').matchAll(/\b(?:start|starting|cancelStart|webrtc|end): OPS\.(\w+)/g)) names.push(ops.get(m[1]))
  names.sort()
  assert.deepEqual([...new Set(names)], ['rigsEnd', 'rigsPlay', 'rigsStartCancel', 'rigsStarting', 'rigsStream', 'rigsWebrtc'])
  for (const n of names) assert.ok(operations.get(n), n)
  for (const n of ['rigsAdd', 'rigsFind', 'rigsDevicePin', 'rigsPair', 'rigsRemove', 'rigsUpdate']) assert.equal(operations.get(n).op['x-witty-auth'], 'admin', n, 'the screens call it')
  assert.ok(operations.get('rigsEnd').op.parameters.some((p) => p.name === 'quit'), 'ending can quit the game')
  assert.match(read('node_modules/@wittywilla/wittycouch/web/player/host.ts'), /quit: 1/)
})

test('the pages reach nothing but the bridge', () => {
  for (const f of sources.filter((f) => f !== 'witty.js')) {
    const text = read(`src/${f}`)
    assert.ok(!/\bfetch\(|XMLHttpRequest|WebSocket|EventSource|sendBeacon|sessionStorage|localStorage|indexedDB|document\.cookie|createObjectURL|\.download\b|window\.open/.test(text), `src/${f} makes no request of its own`)
  }
})

test('the player is the one WittyCouch has, from the commit the crates are built from', () => {
  // The same commit of WittyCouch twice: the crates (Cargo.toml) and the player (package.json and its lock).
  const cargo = [...read('crates/wittyrigs/Cargo.toml').matchAll(/WittyCouch", rev = "([0-9a-f]{40})"/g)].map((m) => m[1])
  assert.ok(cargo.length >= 2 && new Set(cargo).size === 1, 'the crates are one commit')
  const pkg = JSON.parse(read('package.json'))
  assert.equal(pkg.dependencies['@wittywilla/wittycouch'], `git+https://github.com/wittywilla/WittyCouch.git#${cargo[0]}`)
  const lock = JSON.parse(read('package-lock.json')).packages['node_modules/@wittywilla/wittycouch']
  assert.match(lock.resolved, new RegExp(`^git\\+https://github\\.com/wittywilla/WittyCouch\\.git#${cargo[0]}$`), 'the lock holds the same commit')
  // And no copy of it is kept here.
  for (const f of ['Player.tsx', 'input.ts', 'prefs.ts', 'witty.js', 'player.css']) assert.ok(!readdirSync(join(root, 'src')).includes(f), `src/${f} is the shared player's`)
})

test('the commands screens.json declares are the module\'s own wittyrigs: commands, each saying what it does', () => {
  for (const c of screens.commands) {
    assert.ok(c.op.startsWith('wittyrigs:'), c.op)
    assert.ok(c.label && c.description, `${c.op} says what it does`)
  }
})

test('the screens name views, sources and pages that exist, and the play page is the fullscreen one', () => {
  const pages = new Map(screens.pages.map((p) => [p.id, p]))
  const walk = (s, f) => { f(s); (s.children ?? []).forEach((c) => walk(c, f)) }
  for (const p of screens.pages) for (const s of p.sections) walk(s, (n) => {
    if (n.component === 'NativeView') assert.ok(manifest.views[n.props.view.replace('wittyrigs.', '')], n.props.view)
    assert.notEqual(n.props?.view, 'wittyrigs.manage', 'the PCs are managed in screens, not in a page')
    if (n.source) assert.ok(screens.sources.some((x) => x.type === n.source.type), n.source.type)
  })
  assert.equal(pages.get('wittyrigs-play').frame, 'fullscreen')
  assert.equal(screens.navigation, undefined, 'its page is in Settings, not in the main menu')
  assert.ok(JSON.parse(read('witty.json')).extends.menus.every((e) => pages.has(e.run.page)))
  for (const a of manifest.extends.actions) assert.ok(pages.has(a.run.page), a.id)
  const rust = readFileSync(join(root, 'crates/wittyrigs/src/sources.rs'), 'utf8')
  for (const m of rust.matchAll(/PAGE_\w+: &str = "([\w-]+)"/g)) assert.ok(pages.has(m[1]), m[1])
  for (const m of rust.matchAll(/CMD_\w+: &str = "([\w.]+)"/g)) assert.ok(screens.commands.some((c) => c.op === m[1]), m[1])
})

test('the settings settings.json declares are the ones the module reads', () => {
  const settings = JSON.parse(read('settings.json'))
  const rust = readFileSync(join(root, 'crates/wittyrigs/src/settings.rs'), 'utf8')
  // The play settings are each person's, read by the shared play plan (WittyCouch's play.rs).
  for (const k of Object.keys(settings.properties).filter((k) => !k.startsWith('play'))) assert.match(rust, new RegExp(`"${k}"`), `${k} is read`)
  assert.equal(settings.properties.maxStreams.default, 2)
  assert.deepEqual([settings.properties.maxStreams.minimum, settings.properties.maxStreams.maximum], [1, 16])
})

test('the play settings are each person\'s own, and the page keeps them with the module, not in its own storage', () => {
  const settings = JSON.parse(read('settings.json'))
  for (const k of ['playHeight', 'playFrameRate', 'playBitrate']) {
    assert.equal(settings.properties[k]['x-witty-scope'], 'person', k)
    assert.ok(!settings.properties[k].default, `${k}: not chosen (none, or 0 for Automatic) until someone does, so the device's own default holds`)
  }
  assert.deepEqual(settings.properties.playHeight.oneOf.map((o) => o.const), [0, 720, 1080, 1440, 2160])
  assert.deepEqual(settings.properties.playFrameRate.oneOf.map((o) => o.const), [0, 30, 60, 90, 120])
  assert.deepEqual([settings.properties.playBitrate.minimum, settings.properties.playBitrate.maximum], [2000, 150000])
  // How the player keeps them is the shared player's, and tested with it (WittyCouch's test-web.mjs).
})
