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
      assert.ok(statSync(join(out, name, 'app.js')).size < 400 * 1024, 'the page stays small')
    }
    assert.deepEqual(manifest.views.play.features, ['fullscreen', 'pointer-lock', 'gamepad', 'autoplay'])
  } finally {
    rmSync(out, { recursive: true, force: true })
  }
})

test('the manifest says why for everything it asks, and holds the libraries', () => {
  for (const p of manifest.permissions) assert.ok(p.why.length > 20 && p.why.length <= 200, p.capability)
  assert.deepEqual(manifest.permissions.map((p) => p.capability), ['network', 'network.listen.lan', 'data', 'library.read', 'library.write'])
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
  assert.deepEqual(names, ['rigsAdd', 'rigsDevicePin', 'rigsEnd', 'rigsFind', 'rigsList', 'rigsPair', 'rigsPairCancel', 'rigsPairStatus', 'rigsRemove', 'rigsStream', 'rigsSync', 'rigsUpdate', 'rigsWebrtc'])
  for (const n of names) assert.ok(operations.get(n), n)
  for (const n of ['rigsAdd', 'rigsFind', 'rigsDevicePin', 'rigsPair', 'rigsRemove', 'rigsUpdate']) assert.equal(operations.get(n).op['x-witty-auth'], 'admin', n)
  assert.ok(operations.get('rigsEnd').op.parameters.some((p) => p.name === 'quit'), 'ending can quit the game')
  assert.match(read('src/host.ts'), /quit: 1/)
})

test('the pages reach nothing but the bridge', () => {
  for (const f of sources.filter((f) => f !== 'witty.js')) {
    const text = read(`src/${f}`)
    assert.ok(!/\bfetch\(|XMLHttpRequest|WebSocket|EventSource|sendBeacon|sessionStorage|indexedDB|document\.cookie|createObjectURL|\.download\b|window\.open/.test(text), `src/${f} makes no request of its own`)
  }
  for (const f of ['manage.css', 'player.css']) assert.ok(!/@import|url\(\s*["']?(?:https?:)?\/\//.test(read(`src/${f}`)), f)
  assert.match(read('src/Player.tsx'), /new RTCPeerConnection\(\)/, 'no STUN or TURN server of its own is named')
})

test('src/witty.js is the SDK bridge, with params and close', () => {
  const bridge = read('src/witty.js')
  assert.ok(/params:\s*hello\.params/.test(bridge) && /ask\('close'/.test(bridge))
})

test('the commands screens.json runs call routes api.json has, with the placeholders their paths need', () => {
  for (const c of screens.commands) {
    const r = operations.get(c.call)
    assert.ok(r, `${c.op} calls ${c.call}`)
    assert.ok(c.op.startsWith('wittyrigs.'))
    for (const p of r.path.matchAll(/\{(\w+)\}/g)) assert.equal(p[1], 'id', `${c.op}: the row gives the item as id`)
  }
})

test('the screens name views, sources and pages that exist, and the play page is the fullscreen one', () => {
  const pages = new Map(screens.pages.map((p) => [p.id, p]))
  const walk = (s, f) => { f(s); (s.children ?? []).forEach((c) => walk(c, f)) }
  for (const p of screens.pages) for (const s of p.sections) walk(s, (n) => {
    if (n.component === 'NativeView') assert.ok(manifest.views[n.props.view.replace('wittyrigs.', '')], n.props.view)
    if (n.source) assert.ok(screens.sources.some((x) => x.type === n.source.type), n.source.type)
  })
  assert.equal(pages.get('wittyrigs-play').frame, 'fullscreen')
  assert.ok(screens.navigation.every((n) => pages.has(n.page)))
  for (const a of manifest.extends.actions) assert.ok(pages.has(a.run.page), a.id)
  const rust = readFileSync(join(root, 'crates/wittyrigs/src/sources.rs'), 'utf8')
  for (const m of rust.matchAll(/PAGE_\w+: &str = "([\w-]+)"/g)) assert.ok(pages.has(m[1]), m[1])
  for (const m of rust.matchAll(/CMD_\w+: &str = "([\w.]+)"/g)) assert.ok(screens.commands.some((c) => c.op === m[1]), m[1])
})

test('the settings settings.json declares are the ones the module reads', () => {
  const settings = JSON.parse(read('settings.json'))
  const rust = readFileSync(join(root, 'crates/wittyrigs/src/settings.rs'), 'utf8')
  for (const k of Object.keys(settings.properties)) assert.match(rust, new RegExp(`"${k}"`), `${k} is read`)
  assert.equal(settings.properties.maxStreams.default, 2)
  assert.deepEqual([settings.properties.maxStreams.minimum, settings.properties.maxStreams.maximum], [1, 16])
})
