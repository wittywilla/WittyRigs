// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors
// How the player reaches this module: only through the view bridge, by the operations api.json names,
// as the person looking. The player itself, and the rest of what it asks of its host, is WittyCouch's
// (the package `@wittywilla/wittycouch`, built from the same commit as the crates).
import { playerHost, text, type Bridge, type PlayerHost } from '@wittywilla/wittycouch/player/host.ts'

export { applyTheme, type Bridge } from '@wittywilla/wittycouch/player/host.ts'

/** The operations of api.json the player calls. */
export const OPS = {
  stream: 'rigsStream',
  starting: 'rigsStarting',
  cancelStart: 'rigsStartCancel',
  webrtc: 'rigsWebrtc',
  end: 'rigsEnd',
} as const

/** The player's host: which game the page was opened for, from the view's parameters. */
export function rigsHost(b: Bridge): PlayerHost | null {
  const item = text(b.params.item, 40)
  if (!/^[A-Za-z0-9_-]+$/.test(item)) return null
  const ops = { start: OPS.stream, startPath: { id: item }, starting: OPS.starting, cancelStart: OPS.cancelStart, webrtc: OPS.webrtc, end: OPS.end }
  return playerHost(b, ops, text(b.params.title, 200))
}
