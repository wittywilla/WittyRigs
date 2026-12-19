// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors
// The module's side of the player: which routes it calls, for which game. The player's own tests
// (input, prefs, reconnecting, stats, quality) are WittyCouch's, with the code. Node won't run
// TypeScript from inside node_modules, where the shared player's helpers are, so the host is
// bundled first, as the build does it.
import assert from 'node:assert/strict'
import { mkdtempSync, rmSync } from 'node:fs'
import { tmpdir } from 'node:os'
import { join, resolve } from 'node:path'
import { fileURLToPath, pathToFileURL } from 'node:url'
import { after, test } from 'node:test'
import { build } from 'esbuild'

const root = resolve(fileURLToPath(new URL('..', import.meta.url)))
const out = mkdtempSync(join(tmpdir(), 'wittyrigs-host-'))
after(() => rmSync(out, { recursive: true, force: true }))
await build({ entryPoints: [join(root, 'src/host.ts')], outfile: join(out, 'host.mjs'), bundle: true, format: 'esm', platform: 'node', logLevel: 'silent' })
const { OPS, rigsHost } = await import(pathToFileURL(join(out, 'host.mjs')).href)

const bridge = (params) => {
  const calls = []
  return { calls, hello: {}, params, call: async (op, args) => { calls.push([op, args]); return op === 'rigsWebrtc' ? { sdp: 'answer' } : op === 'rigsStarting' ? { phase: 'waking' } : { id: 's1', title: 'Game' } }, close: async () => { calls.push(['close']) } }
}

test('the player is given the game it was opened for', async () => {
  const b = bridge({ item: 'g12', title: 'Space Game' })
  const h = rigsHost(b)
  assert.equal(h.title, 'Space Game')
  assert.equal((await h.start({ width: 1920, height: 1080, fps: 60, bitrate: 20000 })).id, 's1')
  assert.equal(await h.answer('s1', 'offer'), 'answer')
  await h.end('s1', false)
  await h.end('s1', true)
  assert.equal(await h.starting(), 'waking')
  await h.cancelStart()
  h.close()
  assert.deepEqual(b.calls, [
    ['rigsStream', { path: { id: 'g12' }, body: { width: 1920, height: 1080, fps: 60, bitrate: 20000 } }],
    ['rigsWebrtc', { path: { sid: 's1' }, body: { sdp: 'offer' } }],
    ['rigsEnd', { path: { sid: 's1' } }],
    ['rigsEnd', { path: { sid: 's1' }, query: { quit: 1 } }],
    ['rigsStarting', undefined],
    ['rigsStartCancel', undefined],
    ['close'],
  ])
})

test('a page opened with no game, or with anything else in its place, plays nothing', () => {
  for (const params of [{}, { item: '' }, { item: '1/../2' }, { item: '7?x=1' }, { item: {} }]) assert.equal(rigsHost(bridge(params)), null, JSON.stringify(params))
  assert.equal(rigsHost(bridge({ item: 4 })).title, 'Game', 'numbers pass, with a title of its own')
  assert.ok(Object.values(OPS).every((o) => o.startsWith('rigs')))
})
