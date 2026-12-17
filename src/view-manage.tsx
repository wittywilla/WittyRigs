// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors
// The view "manage" (views.manage in witty.json): for an administrator, adding a PC by its address,
// changing its name and addresses, pairing it, and typing a PIN for another device. Apps with no
// module views show the screens' own lists instead.
import { createRoot } from 'react-dom/client'
import Manage from './Manage.tsx'
import { applyTheme } from './host.ts'
import { connect } from './witty.js'

const root = createRoot(document.getElementById('root') as HTMLElement)

async function main() {
  const witty = await connect()
  applyTheme(witty.hello.theme)
  witty.on('theme.changed', applyTheme)
  root.render(<Manage bridge={witty} />)
}

main().catch((e) => {
  root.render(<p role="alert" className="mg-error">{e instanceof Error ? e.message : 'Something went wrong.'}</p>)
})
