// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors
// The view "play" (views.play in witty.json): one game of one of the PCs, streamed into the page.
// It holds no token and asks only this module's own routes through the view bridge.
import { createRoot } from 'react-dom/client'
import Player from './Player.tsx'
import { applyTheme, rigsHost, type Bridge } from './host.ts'
import { connect } from './witty.js'

const root = createRoot(document.getElementById('root') as HTMLElement)

async function main() {
  const witty = (await connect()) as Bridge & { on: (e: string, f: (t: unknown) => void) => void }
  applyTheme(witty.hello.theme)
  witty.on('theme.changed', applyTheme)
  const host = rigsHost(witty)
  if (!host) throw new Error('This page needs a game to play.')
  root.render(<Player host={host} />)
}

main().catch((e) => {
  root.render(<p role="alert" className="ml-fail">{e instanceof Error ? e.message : 'Something went wrong.'}</p>)
})
