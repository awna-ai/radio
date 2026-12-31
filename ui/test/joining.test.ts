import { readdirSync, readFileSync } from 'node:fs'
import { join } from 'node:path'
import { expect, it } from 'vitest'
import { askToJoin, joinRefusalWords, networksMost, readCode, relayNotMarked, unanswered, wholeCode } from '../src/joining'
import { RadioError } from '../src/transport'
import { fixtureTransport } from './fake-transport'

const id = (letter: string) => letter.repeat(64)
const part = (value: unknown) => Buffer.from(JSON.stringify(value)).toString('base64url')
const code = (relays: unknown, parts = ['rn1', id('b'), id('c'), 'secret']) => [...parts, part({ relays })].join('.')

it('reads who made a code and the hosts of its relays', () => {
  expect(readCode(code(['https://relay.example/', 'https://relay.example/again', 'https://two.example:8443']))).toEqual({ kind: 'other', fingerprint: 'c'.repeat(16), relays: ['relay.example', 'two.example:8443'] })
  // Whatever the length of the hints, whose base64 has no padding, and the letters base64url has of its own.
  for (const path of ['', 'a', 'ab', 'abc', '???>>>~~~']) expect(readCode(code([`https://relay.example/${path}`])), path).toMatchObject({ relays: ['relay.example'] })
  expect(readCode(['rj1', id('a'), id('b'), 'secret', 'e30'].join('.'))).toEqual({ kind: 'personal', fingerprint: 'b'.repeat(16), relays: [] })
  expect(wholeCode(' rn1.\n ab\tc ')).toBe('rn1.abc')
})
it.each([
  '', 'rn1.nope', code([], ['rn2', id('b'), id('c'), 'secret']), code([], ['rn1', id('B'), id('c'), 'secret']), code([], ['rn1', id('b'), 'c', 'secret']), code([], ['rn1', id('b'), id('c'), '']),
  `${code([])}.more`, ['rn1', id('b'), id('c'), 'secret', '%%%'].join('.'), ['rn1', id('b'), id('c'), 'secret', ''].join('.'), code('https://relay.example/'), code([7]), code(['http://relay.example/']),
  code(['https://person@relay.example/']), code(['https://relay.example.\u202e/']), code(['https://RELAY.example/']), code([`https://relay.example/${'a'.repeat(2000)}`]),
])('takes no other text for a code: %s', text => { expect(readCode(text)).toBeNull() })

it('knows each refusal by the words Radio has for it', () => {
  const folders = ['radio/src', 'radio/src/server', 'radio-link/src'].map(folder => join(process.cwd(), '../crates', folder))
  const daemon = folders.flatMap(folder => readdirSync(folder).filter(file => file.endsWith('.rs') && !file.endsWith('_tests.rs')).map(file => readFileSync(join(folder, file), 'utf8'))).join('\n')
  const known = [...readFileSync(join(process.cwd(), 'src/joining.ts'), 'utf8').matchAll(/^ {2}\[(['"])(.*?)(?<!\\)\1, /gm)].map(([, , message]) => message!.replaceAll("\\'", "'"))
  expect(known).toHaveLength(19)
  for (const message of [...known, relayNotMarked, 'the network store is busy']) {
    expect(daemon, message).toContain(`"${message}"`)
    if (known.includes(message)) expect(joinRefusalWords(message)).not.toContain('Radio refused it')
  }
  expect(daemon).toContain(`NETWORKS_OTHER_MAX: usize = ${networksMost};`)
  expect(joinRefusalWords('constructor')).toBe('Radio refused it: constructor')
})
it('names the step that the screen has for a network that is in the way', () => {
  const words = ['that network was left', 'this computer was removed from that network', 'too many networks; at most 8 besides the personal one'].map(joinRefusalWords)
  for (const said of words) { expect(said).toMatch(/delete it here/i); expect(said).toContain('page'); expect(said).not.toContain('forget') }
})
it('asks again only where nobody said no', () => {
  const failed = (kind: 'unreachable' | 'refused' | 'unreadable', message: string) => unanswered(new RadioError('network_join', kind, message))
  expect([failed('unreachable', 'Radio is not reachable'), failed('refused', 'the computer could not be reached'), failed('refused', 'the computer did not answer'), failed('refused', 'the network store is busy')]).toEqual([true, true, true, true])
  expect([failed('refused', 'the join was refused'), failed('refused', relayNotMarked), failed('unreadable', 'x')]).toEqual([false, false, false])
})
it('reads Radio’s answer to a join', async () => {
  const network = { id: id('b'), name: 'riverside', scope: 'external', state: 'member' }
  const ask = (answer: Record<string, unknown>) => askToJoin(fixtureTransport({ network_join: answer }), 'rn1', 'Jordan')
  expect(await ask({ ok: true, waiting: true })).toBeNull()
  expect(await ask({ ok: true, network, confirming: true })).toEqual({ id: id('b'), name: 'riverside', scope: 'external', confirming: true })
  expect(await ask({ ok: true, network })).toMatchObject({ confirming: false })
  for (const answer of [{ waiting: false }, { waiting: 'soon' }, { network: null }, { network: { ...network, scope: 1 } }, { network: { ...network, id: undefined } }, { network: { ...network, name: null } }]) await expect(ask({ ok: true, ...answer })).rejects.toMatchObject({ kind: 'unreadable' })
})
