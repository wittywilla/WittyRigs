// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors
import assert from 'node:assert/strict'
import { test } from 'node:test'
import { addressOf, OPS, rigsHost } from '../src/host.ts'

const bridge = (params) => {
  const calls = []
  return { calls, hello: {}, params, call: async (op, args) => { calls.push([op, args]); return op === 'rigsWebrtc' ? { sdp: 'answer' } : { id: 's1', title: 'Game' } }, close: async () => { calls.push(['close']) } }
}

test('the player is given the game it was opened for', async () => {
  const b = bridge({ item: 'g12', title: 'Space Game' })
  const h = rigsHost(b)
  assert.equal(h.title, 'Space Game')
  assert.equal((await h.start({ width: 1920, height: 1080, fps: 60, bitrate: 20000 })).id, 's1')
  assert.equal(await h.answer('s1', 'offer'), 'answer')
  await h.end('s1', false)
  await h.end('s1', true)
  h.close()
  assert.deepEqual(b.calls, [
    ['rigsStream', { path: { id: 'g12' }, body: { width: 1920, height: 1080, fps: 60, bitrate: 20000 } }],
    ['rigsWebrtc', { path: { sid: 's1' }, body: { sdp: 'offer' } }],
    ['rigsEnd', { path: { sid: 's1' } }],
    ['rigsEnd', { path: { sid: 's1' }, query: { quit: 1 } }],
    ['close'],
  ])
})

test('a page opened with no game, or with anything else in its place, plays nothing', () => {
  for (const params of [{}, { item: '' }, { item: '1/../2' }, { item: '7?x=1' }, { item: {} }]) assert.equal(rigsHost(bridge(params)), null, JSON.stringify(params))
  assert.equal(rigsHost(bridge({ item: 4 })).title, 'Game', 'numbers pass, with a title of its own')
  assert.ok(Object.values(OPS).every((o) => o.startsWith('rigs')))
})

test('a found PC is added by the address that reaches it', () => {
  assert.equal(addressOf({ address: '10.0.0.5', port: 47989 }), '10.0.0.5')
  assert.equal(addressOf({ address: '10.0.0.5', port: 0 }), '10.0.0.5')
  assert.equal(addressOf({ address: '10.0.0.5', port: 48000 }), '10.0.0.5:48000')
})
