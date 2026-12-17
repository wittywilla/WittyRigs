// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors
// How the pages reach the module: only through the view bridge, by the operations api.json names,
// as the person looking. Nothing here holds a token or makes a request of its own.

export type StreamRequest = { width: number; height: number; fps: number; bitrate: number }
export type StreamInfo = { id: string; title: string; width?: number; height?: number; fps?: number }

/** What the player needs of its page. */
export interface RigsHost {
  title: string
  start(req: StreamRequest): Promise<StreamInfo>
  answer(sid: string, sdp: string): Promise<string>
  end(sid: string, quit: boolean): Promise<void>
  close(): void
}

/** The parts of the bridge (src/witty.js) the pages use. */
export type Bridge = {
  hello: { person?: { admin?: boolean }; theme?: unknown }
  params: Record<string, unknown>
  call: (operation: string, args?: { path?: Record<string, string | number>; query?: Record<string, string | number | boolean>; body?: unknown }) => Promise<unknown>
  close: (result?: unknown) => Promise<unknown>
}

/** The operations of api.json the pages call. */
export const OPS = {
  stream: 'rigsStream',
  webrtc: 'rigsWebrtc',
  end: 'rigsEnd',
  list: 'rigsList',
  find: 'rigsFind',
  add: 'rigsAdd',
  update: 'rigsUpdate',
  remove: 'rigsRemove',
  pair: 'rigsPair',
  pairStatus: 'rigsPairStatus',
  pairCancel: 'rigsPairCancel',
  devicePin: 'rigsDevicePin',
  wake: 'rigsWake',
  sync: 'rigsSync',
} as const

const text = (v: unknown, max: number) => (typeof v === 'string' ? v : typeof v === 'number' ? String(v) : '').slice(0, max)

/** The player's host: which game the page was opened for, from the view's parameters. */
export function rigsHost(b: Bridge): RigsHost | null {
  const item = text(b.params.item, 40)
  if (!/^[A-Za-z0-9_-]+$/.test(item)) return null
  return {
    title: text(b.params.title, 200) || 'Game',
    start: (req) => b.call(OPS.stream, { path: { id: item }, body: req }) as Promise<StreamInfo>,
    answer: async (sid, sdp) => ((await b.call(OPS.webrtc, { path: { sid }, body: { sdp } })) as { sdp: string }).sdp,
    end: async (sid, quit) => {
      await b.call(OPS.end, { path: { sid }, ...(quit ? { query: { quit: 1 } } : {}) })
    },
    close: () => void b.close().catch(() => {}),
  }
}

/** Puts the host's look on the page: the mode, and every token it gives as a custom property. */
export function applyTheme(theme: unknown) {
  const t = theme as { mode?: string; tokens?: Record<string, string | number> } | null
  const root = document.documentElement
  if (t?.mode === 'light' || t?.mode === 'dark') root.dataset.mode = t.mode
  for (const [k, v] of Object.entries(t?.tokens ?? {})) {
    if (/^(--)?[a-z0-9-]{1,40}$/.test(k)) root.style.setProperty(k.startsWith('--') ? k : '--' + k, String(v))
  }
}

/** The address a found PC is added by. */
export const addressOf = (f: { address: string; port: number }) => (f.port && f.port !== 47989 ? `${f.address}:${f.port}` : f.address)
