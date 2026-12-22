// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors
// How the player reaches this module: only through the view bridge, by the operations api.json names,
// as the person looking. The player itself, and the rest of what it asks of its host, is WittyCouch's
// (the package `@wittywilla/wittycouch`, built from the same commit as the crates).
import { playerHost, text, type Bridge, type PlayerHost } from '@wittywilla/wittycouch/player/host.ts'

export { applyTheme, type Bridge } from '@wittywilla/wittycouch/player/host.ts'

/** The operations of api.json the player calls. */
export const OPS = {
  plan: 'rigsPlay',
  stream: 'rigsStream',
  starting: 'rigsStarting',
  cancelStart: 'rigsStartCancel',
  webrtc: 'rigsWebrtc',
  end: 'rigsEnd',
} as const

/**
 * The player's host: which game the page was opened for, from the view's parameters (`item`, as a page or
 * the app's player opens it). The module is asked first, as the person looking: a game they can't see, one
 * they may not join now, or no answer at all, and there is no player, only why.
 */
export async function rigsHost(b: Bridge): Promise<PlayerHost | null> {
  const item = text(b.params.item, 40)
  if (!/^[A-Za-z0-9_-]+$/.test(item)) return null
  const plan = (await b.call(OPS.plan, { path: { id: item }, body: { client: 'browser' } })) as
    | { mayJoin?: unknown; message?: unknown; game?: { title?: unknown } }
    | null
  if (plan?.mayJoin !== true) throw new Error(text(plan?.message, 300) || 'Someone else is playing on that PC.')
  const ops = { start: OPS.stream, startPath: { id: item }, starting: OPS.starting, cancelStart: OPS.cancelStart, webrtc: OPS.webrtc, end: OPS.end }
  return playerHost(b, ops, text(b.params.title, 200) || text(plan.game?.title, 200))
}
