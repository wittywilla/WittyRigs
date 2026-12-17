// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors
import { useCallback, useEffect, useRef, useState } from 'react'
import { addressOf, OPS, type Bridge } from './host.ts'
import './manage.css'

type View = Bridge & { notify?: (t: string, tone?: string) => Promise<unknown>; resize?: (h: number) => Promise<unknown> }
type Found = { name: string; address: string; port: number; added: boolean }
type Rig = { id: number; name: string; state: string; message: string; paired: boolean; address?: string; remoteAddress?: string; hasMac?: boolean; public?: boolean }
type Pairing = { state: string; pin?: string; message?: string }

const fail = (e: unknown, fallback: string) => (e instanceof Error && e.message ? e.message : fallback)

export default function Manage({ bridge }: { bridge: View }) {
  const [rigs, setRigs] = useState<Rig[]>([])
  const [address, setAddress] = useState('')
  const [found, setFound] = useState<Found[] | null>(null)
  const [busy, setBusy] = useState(false)
  const [error, setError] = useState('')
  const [askPublic, setAskPublic] = useState('')
  const box = useRef<HTMLDivElement | null>(null)

  useEffect(() => {
    const el = box.current
    if (!el || !bridge.resize) return
    const ro = new ResizeObserver(() => void bridge.resize?.(el.offsetHeight + 8).catch(() => {}))
    ro.observe(el)
    return () => ro.disconnect()
  }, [bridge])

  const load = useCallback(async () => {
    try {
      setRigs((await bridge.call(OPS.list)) as Rig[])
    } catch (e) {
      setError(fail(e, 'The PCs could not be listed.'))
    }
  }, [bridge])
  useEffect(() => void load(), [load])

  const add = async (addr: string, confirmPublic = false) => {
    setBusy(true)
    setError('')
    setAskPublic('')
    try {
      const r = (await bridge.call(OPS.add, { body: { address: addr, confirmPublic } })) as Rig
      setAddress('')
      setFound(null)
      void bridge.notify?.(`${r.name} was added. Pair it next.`)
      await load()
    } catch (e) {
      const msg = fail(e, "That PC couldn't be added.")
      const p = (e as { problem?: { status?: number } }).problem
      if (p?.status === 409 && /internet/.test(msg)) setAskPublic(addr)
      setError(msg)
    } finally {
      setBusy(false)
    }
  }
  const find = async () => {
    setBusy(true)
    setError('')
    try {
      setFound((await bridge.call(OPS.find)) as Found[])
    } catch (e) {
      setError(fail(e, 'Looking failed.'))
    } finally {
      setBusy(false)
    }
  }

  return (
    <div className="mg-root" ref={box}>
      <section aria-label="Add a PC">
        <h2>Add a PC by its address</h2>
        <form onSubmit={(e) => { e.preventDefault(); if (address.trim()) void add(address.trim()) }}>
          <label>
            Its address
            <input value={address} onChange={(e) => setAddress(e.target.value)} placeholder="192.168.1.20" autoCapitalize="off" autoCorrect="off" spellCheck={false} maxLength={300} />
          </label>
          <button disabled={busy || !address.trim()}>{busy ? 'Checking…' : 'Add'}</button>
        </form>
        {askPublic && <p><button type="button" onClick={() => void add(askPublic, true)}>Add it anyway</button></p>}
        <p><button type="button" onClick={find} disabled={busy}>Find PCs on the network</button></p>
        {found && (found.length === 0
          ? <p className="mg-note">None answered. Type its address instead.</p>
          : <ul>{found.map((f) => (
            <li key={addressOf(f)}><span><b>{f.name}</b> <span className="mg-note">{f.address}</span></span>
              {f.added ? <span className="mg-note">Already added</span> : <button type="button" disabled={busy} onClick={() => void add(addressOf(f))}>Add</button>}</li>
          ))}</ul>)}
        {error && <p role="alert" className="mg-error">{error}</p>}
      </section>
      {rigs.map((r) => <RigEditor key={r.id} rig={r} bridge={bridge} onChange={load} />)}
      <details>
        <summary>The PC needs Sunshine</summary>
        <p>Sunshine is a free program that shares a PC's games. Whoever owns the PC installs it from <a href="https://github.com/LizardByte/Sunshine/releases/latest" target="_blank" rel="noreferrer noopener">its own releases page</a>, and sets a user name and password in its web page on that PC.</p>
        <p className="mg-note">A PC over the internet needs its owner to have opened its ports, which puts it on the internet: a private network is safer.</p>
      </details>
    </div>
  )
}

function RigEditor({ rig, bridge, onChange }: { rig: Rig; bridge: View; onChange: () => Promise<void> }) {
  const [name, setName] = useState(rig.name)
  const [addr, setAddr] = useState(rig.address ?? '')
  const [remote, setRemote] = useState(rig.remoteAddress ?? '')
  const [mac, setMac] = useState('')
  const [pairing, setPairing] = useState<Pairing | null>(null)
  const [dev, setDev] = useState({ pin: '', device: '', username: '', password: '' })
  const [msg, setMsg] = useState('')
  const [ask, setAsk] = useState(false)
  const path = { id: rig.id }

  // Polls only while a pairing waits for its PIN.
  useEffect(() => {
    if (pairing?.state !== 'waiting') return
    const t = setInterval(() => {
      bridge.call(OPS.pairStatus, { path }).then((p) => {
        setPairing(p as Pairing)
        if ((p as Pairing).state !== 'waiting') void onChange()
      }).catch(() => {})
    }, 2000)
    return () => clearInterval(t)
  }, [pairing?.state])

  const run = async (f: () => Promise<unknown>, done = '') => {
    setMsg('')
    try {
      await f()
      if (done) setMsg(done)
      await onChange()
    } catch (e) {
      const m = fail(e, 'That did not work.')
      setAsk((e as { problem?: { status?: number } }).problem?.status === 409 && /internet/.test(m))
      setMsg(m)
    }
  }
  const save = (confirmPublic = false) => run(() => bridge.call(OPS.update, { path, body: { name, address: addr, remoteAddress: remote, ...(mac ? { mac } : {}), confirmPublic } }), 'Saved.')

  return (
    <section aria-label={rig.name} className="mg-rig">
      <h2>{rig.name} <span className="mg-note">{rig.state}</span></h2>
      <form onSubmit={(e) => { e.preventDefault(); void save() }}>
        <label>Name<input value={name} onChange={(e) => setName(e.target.value)} maxLength={100} /></label>
        <label>Address<input value={addr} onChange={(e) => setAddr(e.target.value)} spellCheck={false} /></label>
        <label>Address away from home<input value={remote} onChange={(e) => setRemote(e.target.value)} spellCheck={false} /></label>
        <label>Wake address{rig.hasMac ? ' (set)' : ''}<input value={mac} onChange={(e) => setMac(e.target.value)} spellCheck={false} placeholder="aa:bb:cc:dd:ee:ff" /></label>
        <button>Save</button>
      </form>
      {ask && <p><button type="button" onClick={() => void save(true)}>Save it anyway</button></p>}
      <p className="mg-actions">
        {pairing?.state === 'waiting'
          ? <button type="button" onClick={() => void run(async () => setPairing((await bridge.call(OPS.pairCancel, { path })) && null))}>Stop pairing</button>
          : <button type="button" onClick={() => void run(async () => setPairing((await bridge.call(OPS.pair, { path })) as Pairing))}>{rig.paired ? 'Pair again' : 'Pair this PC'}</button>}
        {rig.paired && <button type="button" onClick={() => void run(() => bridge.call(OPS.sync, { path }), 'Its games were read again.')}>Read its games again</button>}
        <button type="button" onClick={() => { if (window.confirm(`Remove ${rig.name}, its library and its games?`)) void run(() => bridge.call(OPS.remove, { path })) }}>Remove</button>
      </p>
      {pairing?.state === 'waiting' && <p role="status">Type this PIN into Sunshine on that PC: <b className="mg-pin">{pairing.pin}</b></p>}
      {pairing && pairing.state !== 'waiting' && pairing.message && <p role="status">{pairing.message}</p>}
      {rig.paired && (
        <details>
          <summary>Pair another device with this PC</summary>
          <form onSubmit={(e) => { e.preventDefault(); void run(() => bridge.call(OPS.devicePin, { path, body: dev }), 'The device was paired.').then(() => setDev({ pin: '', device: '', username: '', password: '' })) }}>
            <label>PIN shown on the device<input value={dev.pin} onChange={(e) => setDev({ ...dev, pin: e.target.value })} inputMode="numeric" maxLength={8} autoComplete="off" /></label>
            <label>Device name<input value={dev.device} onChange={(e) => setDev({ ...dev, device: e.target.value })} maxLength={100} /></label>
            <label>Sunshine user name<input value={dev.username} onChange={(e) => setDev({ ...dev, username: e.target.value })} autoComplete="off" /></label>
            <label>Sunshine password<input type="password" value={dev.password} onChange={(e) => setDev({ ...dev, password: e.target.value })} autoComplete="off" /></label>
            <button disabled={!dev.pin}>Pair the device</button>
          </form>
          <p className="mg-note">The password is used once and never kept.</p>
        </details>
      )}
      {msg && <p role="status" className="mg-note">{msg}</p>}
    </section>
  )
}
