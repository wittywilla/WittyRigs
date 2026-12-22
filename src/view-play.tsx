// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors
// The view "play" (views.play in witty.json): one game of one of the PCs, streamed into the page by the
// player WittyCouch and WittyRigs share (the package `@wittywilla/wittycouch`). It holds no token and
// asks only this module's own routes through the view bridge.
import { mountPlayer } from '@wittywilla/wittycouch/player'
import { rigsHost } from './host.ts'

void mountPlayer(rigsHost, 'This page needs a game to play.')
