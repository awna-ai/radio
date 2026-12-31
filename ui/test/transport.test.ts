import { describe, expect, it } from 'vitest'
import refused from '../../contract/v1/101-log_read_limit_refused.json'
import { callRadio, noNetwork, readAbout, readComputers, RadioError } from '../src/transport'
import { fixtureTransport } from './fake-transport'

const about = { state: 'running', started_at: 1700000000, version: '0.0.0', installed_by: null, installed_version: null, apps: [] }

describe('the transport', () => {
  it('returns an ok answer and forwards the request', async () => {
    const fake = fixtureTransport()
    expect(await callRadio(fake, 'read', { room: 'garden' })).toMatchObject({ ok: true })
    expect(fake.calls).toEqual([{ op: 'read', request: { room: 'garden' } }])
  })
  it('carries Radio’s refusal text', async () => {
    const fake = fixtureTransport({ log_read: refused.response })
    await expect(callRadio(fake, 'log_read')).rejects.toMatchObject({ name: 'RadioError', op: 'log_read', kind: 'refused', message: 'limit must be 1 to 200' })
  })
  it('uses a fallback for a refusal without text', async () => {
    await expect(callRadio(fixtureTransport({ about: { ok: false } }), 'about')).rejects.toMatchObject({ kind: 'refused', message: 'Radio refused the request' })
  })
  it('turns a rejected transport into an unreachable error', async () => {
    await expect(callRadio(fixtureTransport({ about: 'unreachable' }), 'about')).rejects.toMatchObject({ name: 'RadioError', op: 'about', kind: 'unreachable', message: 'Radio is not reachable' })
  })
  it.each([null, [], 'answer', {}, { ok: 'true' }, new Date()].map((answer) => [answer]))('refuses an unreadable answer %j', async (answer) => {
    await expect(callRadio({ call: async () => answer }, 'about')).rejects.toMatchObject({ kind: 'unreadable', message: 'Radio sent an answer this screen cannot read' })
  })
  it('maps the recorded about answer', async () => {
    const fake = fixtureTransport()
    expect(await readAbout(fake)).toEqual({ state: 'running', startedAt: 1700000000, version: '0.0.0', name: '0.0.0', installedBy: null, installedVersion: null, apps: [] })
    expect(fake.calls).toEqual([{ op: 'about', request: undefined }])
  })
  it('maps the installer and installed version without swapping them', async () => {
    expect(await readAbout(fixtureTransport({ about: { ok: true, about: { ...about, installed_by: 'Atlas', installed_version: '2.4.0' } } }))).toMatchObject({ installedBy: 'Atlas', installedVersion: '2.4.0' })
  })
  it('refuses a timestamp that overflows when JSON is parsed', async () => {
    await expect(readAbout(fixtureTransport({ about: { ok: true, about: { ...about, started_at: JSON.parse('1e400') } } }))).rejects.toMatchObject({ op: 'about', kind: 'unreadable' })
  })
  it('maps app versions and a missing app version', async () => {
    expect(await readAbout(fixtureTransport({ about: { ok: true, about: { ...about, apps: [{ app: 'Atlas', app_version: '1' }, { app: 'Birch' }] } } }))).toMatchObject({ apps: [{ app: 'Atlas', appVersion: '1' }, { app: 'Birch', appVersion: null }] })
  })
  it('maps each app\'s members, and a missing or null count as unknown', async () => {
    expect(await readAbout(fixtureTransport({ about: { ok: true, about: { ...about, apps: [{ app: 'Atlas', members: 0 }, { app: 'Birch', members: 2 }, { app: 'Cedar' }, { app: 'Dune', members: null }] } } })))
      .toMatchObject({ apps: [{ app: 'Atlas', members: 0 }, { app: 'Birch', members: 2 }, { app: 'Cedar', members: null }, { app: 'Dune', members: null }] })
  })
  it.each([-1, 1.5, '2', Number.MAX_SAFE_INTEGER + 1])('refuses an unreadable members count %j', async (members) => {
    await expect(readAbout(fixtureTransport({ about: { ok: true, about: { ...about, apps: [{ app: 'Atlas', members }] } } }))).rejects.toMatchObject({ op: 'about', kind: 'unreadable' })
  })
  it.each([['birch-desk', 'birch-desk'], [null, null], ['', null], [undefined, null]])('maps this computer\'s name %j', async (name, expected) => {
    expect(await readAbout(fixtureTransport({ about: { ok: true, about: { ...about, name } } }))).toMatchObject({ name: expected })
  })
  it.each([7, {}, []].map((name) => [name]))('refuses an unreadable name %j', async (name) => {
    await expect(readAbout(fixtureTransport({ about: { ok: true, about: { ...about, name } } }))).rejects.toMatchObject({ op: 'about', kind: 'unreadable' })
  })
  it.each([{ version: 1 }, { apps: [{}] }, { installed_by: undefined }, { installed_version: 1 }, { state: null }, { started_at: '2026-01-01T00:00:00Z' }, { started_at: null }, { apps: [{ app: 'Atlas', app_version: 1 }] }, { apps: null }])('refuses malformed about fields %j', async (fields) => {
    await expect(readAbout(fixtureTransport({ about: { ok: true, about: { ...about, ...fields } } }))).rejects.toMatchObject({ op: 'about', kind: 'unreadable' })
  })
  it.each([null, [], 'about', undefined].map((answer) => [answer]))('refuses an unreadable about object %j', async (value) => {
    await expect(readAbout(fixtureTransport({ about: { ok: true, about: value } }))).rejects.toBeInstanceOf(RadioError)
  })
  it('maps the recorded empty computer list', async () => {
    expect(await readComputers(fixtureTransport())).toEqual([])
  })
  it('carries Radio’s refusal while this computer is in no network', async () => {
    await expect(readComputers(fixtureTransport({ computer_list: { ok: false, error: noNetwork } }))).rejects.toMatchObject({ op: 'computer_list', kind: 'refused', message: 'not in a fleet' })
  })
  it('maps computers and defaults missing names and trust', async () => {
    expect(await readComputers(fixtureTransport({ computer_list: { ok: true, computers: [{ id: 'a', state: 'accepted', trusted: true }, { id: 'b', name: 'Birch', state: 'pending' }] } }))).toEqual([{ id: 'a', name: null, state: 'accepted', trusted: true, invitedBy: null, lastSeen: null, shared: false }, { id: 'b', name: 'Birch', state: 'pending', trusted: false, invitedBy: null, lastSeen: null, shared: false }])
  })
  it.each([null, {}, [null], [{ id: 1, state: 'accepted' }], [{ id: 'a', state: null }], [{ id: 'a', state: 'pending', name: 1 }], [{ id: 'a', state: 'pending', trusted: null }]].map((computers) => [computers]))('refuses malformed computer lists %j', async (computers) => {
    await expect(readComputers(fixtureTransport({ computer_list: { ok: true, computers } }))).rejects.toMatchObject({ op: 'computer_list', kind: 'unreadable' })
  })
})

it.each(['b', null])('keeps the inviter %j', async invitedBy => {
  expect(await readComputers(fixtureTransport({ computer_list: { ok: true, computers: [{ id: 'a', state: 'pending', invited_by: invitedBy }] } }))).toMatchObject([{ invitedBy }])
})
it.each([1, false, {}, []])('refuses an unreadable inviter %j', async invited_by => {
  await expect(readComputers(fixtureTransport({ computer_list: { ok: true, computers: [{ id: 'a', state: 'pending', invited_by }] } }))).rejects.toMatchObject({ op: 'computer_list', kind: 'unreadable' })
})
it.each([[1700000000, 1700000000], [0, 0], [8.64e12, 8.64e12], [null, null], [undefined, null]])('maps when a computer was last seen %j', async (last_seen, lastSeen) => {
  expect(await readComputers(fixtureTransport({ computer_list: { ok: true, computers: [{ id: 'a', state: 'accepted', last_seen }] } }))).toMatchObject([{ lastSeen }])
})
it.each([[true, true], [false, false], [undefined, false], [null, false], ['yes', false]])('takes only a clear word that a computer is a shared one: %j', async (shared, read) => {
  expect(await readComputers(fixtureTransport({ computer_list: { ok: true, computers: [{ id: 'a', state: 'accepted', shared }] } }))).toMatchObject([{ shared: read }])
})
it.each(['x', -1, JSON.parse('1e400'), true, 1e300, 8.64e12 + 1])('refuses an unreadable last seen %j', async last_seen => {
  await expect(readComputers(fixtureTransport({ computer_list: { ok: true, computers: [{ id: 'a', state: 'accepted', last_seen }] } }))).rejects.toMatchObject({ op: 'computer_list', kind: 'unreadable' })
})
