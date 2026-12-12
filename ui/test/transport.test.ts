import { describe, expect, it } from 'vitest'
import refused from '../../contract/v1/101-log_read_limit_refused.json'
import { callRadio, readAbout, readComputers, RadioError } from '../src/transport'
import { fixtureTransport } from './fake-transport'

const about = { state: 'running', started_at: 1700000000, version: '0.0.0', installed_by: null, installed_version: null, apps: [] }

describe('the transport', () => {
  it('returns an ok answer and forwards the request', async () => {
    const fake = fixtureTransport()
    expect(await callRadio(fake, 'about', { extra: true })).toMatchObject({ ok: true })
    expect(fake.calls).toEqual([{ op: 'about', request: { extra: true } }])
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
    expect(await readAbout(fake)).toEqual({ state: 'running', startedAt: 1700000000, version: '0.0.0', installedBy: null, installedVersion: null, apps: [] })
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
  it.each([{ version: 1 }, { apps: [{}] }, { installed_by: undefined }, { installed_version: 1 }, { state: null }, { started_at: '2026-01-01T00:00:00Z' }, { started_at: null }, { apps: [{ app: 'Atlas', app_version: 1 }] }, { apps: null }])('refuses malformed about fields %j', async (fields) => {
    await expect(readAbout(fixtureTransport({ about: { ok: true, about: { ...about, ...fields } } }))).rejects.toMatchObject({ op: 'about', kind: 'unreadable' })
  })
  it.each([null, [], 'about', undefined].map((answer) => [answer]))('refuses an unreadable about object %j', async (value) => {
    await expect(readAbout(fixtureTransport({ about: { ok: true, about: value } }))).rejects.toBeInstanceOf(RadioError)
  })
  it('maps the recorded empty computer list', async () => {
    expect(await readComputers(fixtureTransport())).toEqual([])
  })
  it('maps computers and defaults missing names and trust', async () => {
    expect(await readComputers(fixtureTransport({ computer_list: { ok: true, computers: [{ id: 'a', state: 'accepted', trusted: true }, { id: 'b', name: 'Birch', state: 'pending' }] } }))).toEqual([{ id: 'a', name: null, state: 'accepted', trusted: true, invitedBy: null }, { id: 'b', name: 'Birch', state: 'pending', trusted: false, invitedBy: null }])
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
