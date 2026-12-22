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

const bridge = (params, plan = { mayJoin: true, game: { title: 'Found Game' } }) => {
  const calls = []
  return { calls, hello: {}, params, call: async (op, args) => { calls.push([op, args]); return op === 'rigsPlay' ? plan : op === 'rigsWebrtc' ? { sdp: 'answer' } : op === 'rigsStarting' ? { phase: 'waking' } : { id: 's1', title: 'Game' } }, close: async () => { calls.push(['close']) } }
}

test('the player is given the game it was opened for', async () => {
  const b = bridge({ item: 'g12', title: 'Space Game' })
  const h = await rigsHost(b)
  assert.equal(h.title, 'Space Game')
  assert.equal((await h.start({ width: 1920, height: 1080, fps: 60, bitrate: 20000 })).id, 's1')
  assert.equal(await h.answer('s1', 'offer'), 'answer')
  await h.end('s1', false)
  await h.end('s1', true)
  assert.equal(await h.starting(), 'waking')
  await h.cancelStart()
  h.close()
  assert.deepEqual(b.calls, [
    ['rigsPlay', { path: { id: 'g12' }, body: { client: 'browser' } }],
    ['rigsStream', { path: { id: 'g12' }, body: { width: 1920, height: 1080, fps: 60, bitrate: 20000 } }],
    ['rigsWebrtc', { path: { sid: 's1' }, body: { sdp: 'offer' } }],
    ['rigsEnd', { path: { sid: 's1' } }],
    ['rigsEnd', { path: { sid: 's1' }, query: { quit: 1 } }],
    ['rigsStarting', undefined],
    ['rigsStartCancel', undefined],
    ['close'],
  ])
})

test('a page opened with no game, or with anything else in its place, plays nothing', async () => {
  for (const params of [{}, { item: '' }, { item: '1/../2' }, { item: '7?x=1' }, { item: {} }]) assert.equal(await rigsHost(bridge(params)), null, JSON.stringify(params))
  assert.equal((await rigsHost(bridge({ item: 4 }))).title, 'Found Game', 'numbers pass, with the title the module gives')
  assert.ok(Object.values(OPS).every((o) => o.startsWith('rigs')))
})

test('a game the person may not see or join has no player', async () => {
  for (const plan of [{}, null, { mayJoin: false }, { mayJoin: 'yes' }]) await assert.rejects(rigsHost(bridge({ item: 'g1' }, plan)), JSON.stringify(plan))
  const refused = bridge({ item: 'g1' })
  refused.call = async () => { throw new Error('not found') }
  await assert.rejects(rigsHost(refused), /not found/)
})
