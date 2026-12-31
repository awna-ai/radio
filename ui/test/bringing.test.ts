import { expect, it } from 'vitest'
import { bringIn, canPick, leftOut, quotable, targets } from '../src/bringing'
import type { Network } from '../src/networks'
import type { Message, Room } from '../src/rooms'
import { fixtureTransport } from './fake-transport'

const [home, studio, makers, library] = ['a', 'b', 'c', 'd'].map(letter => letter.repeat(64)) as [string, string, string, string]
const network = (id: string, name: string, scope: string, extra: Partial<Network> = {}): Network => ({ id, name, scope, state: 'member', worksTogether: false, direct: false, full: false, ...extra })
const networks = [network(home, 'home', 'personal'), network(studio, 'studio', 'internal'), network(makers, 'makers', 'external'), network(library, 'library', 'external')]
const room = (id: string, at: string, scope: string, extra: Partial<Room> = {}): Room => ({ id, home: 'test-host', title: id, created: 1, lastSeq: 1, network: at, scope, ...extra })
const rooms = [room('garden', 'local', 'local'), room('handoff', home, 'personal'), room('queue', studio, 'internal'), room('swap', makers, 'external'), room('shelf', library, 'external')]
const names = (from: Room, list = rooms, known = networks) => targets(from, list, known).map(item => item.id)
const message = (seq: number, extra: Partial<Message> = {}): Message => ({ seq, kind: 'post', authorHost: 'h', author: { kind: 'human', name: 'mara' }, body: `m${seq}`, sentAt: 1, ...extra })

it('brings nothing from the rooms only the person writes in', () => {
  expect(quotable(room('garden', 'local', 'local'))).toBe(false)
  expect(quotable(room('handoff', home, 'personal'))).toBe(false)
  expect(quotable(room('queue', studio, 'internal'))).toBe(true)
  expect(quotable(room('swap', makers, 'external'))).toBe(true)
})
it('takes posts only, and none a moderator hid or that has a note of Radio’s', () => {
  expect(canPick(message(1))).toBe(true)
  for (const extra of [{ kind: 'status_set' }, { kind: 'quote' }, { hidden: true as const }, { note: 'Another message had this number.' }]) expect(canPick(message(1, extra))).toBe(false)
})
it('offers only rooms trusted more, the most trusted first', () => {
  expect(names(rooms[3]!)).toEqual(['garden', 'handoff', 'queue'])
  expect(names(rooms[2]!)).toEqual(['garden', 'handoff'])
  expect(names(rooms[2]!, [...rooms, room('second', studio, 'internal')])).toEqual(['garden', 'handoff'])
})
it('offers an internal room only for what came from an external network alone', () => {
  expect(names(room('swap', makers, 'external', { sharedWith: library }))).toEqual(['garden', 'handoff', 'queue'])
  for (const from of [room('swap', makers, 'external', { sharedWith: studio }), room('swap', makers, 'external', { sharedWith: 'e'.repeat(64) }), room('swap', makers, 'unknown')]) expect(names(from)).toEqual(['garden', 'handoff'])
  // Radio may know a mark for a network this computer is no longer in, and lists none.
  for (const state of ['left', 'removed']) {
    const known = networks.map(item => item.id === library ? { ...item, state } : item)
    expect(names(room('swap', makers, 'external', { sharedWith: library }), rooms, known)).toEqual(['garden', 'handoff'])
    expect(names(rooms[3]!, [room('plans', studio, 'internal', { sharedWith: home })], networks.map(item => item.id === home ? { ...item, state } : item))).toEqual([])
  }
})
it('offers no room others may be in through a link the person trusts less, nor one that takes no post', () => {
  const swap = rooms[3]!
  expect(names(swap, [room('plans', studio, 'internal', { sharedWith: makers }), room('plans', studio, 'internal', { sharedWith: 'e'.repeat(64) })])).toEqual([])
  expect(names(swap, [room('plans', studio, 'internal', { sharedWith: home })])).toEqual(['plans'])
  for (const state of ['left', 'removed', 'asked']) expect(names(swap, rooms, networks.map(item => item.id === studio ? { ...item, state } : item))).toEqual(['garden', 'handoff'])
  expect(names(swap, rooms, networks.filter(item => item.id !== home))).toEqual(['garden', 'queue'])
})
it('names each room with its network, and its id too where two have one title', () => {
  const list = [room('b', 'local', 'local', { title: 'Plans' }), room('a', 'local', 'local', { title: 'Bees' }), room('c', home, 'personal', { title: 'Plans' }), room('d', studio, 'internal', { title: 'Plans' }), room('e', studio, 'internal', { title: 'Plans' })]
  expect(targets(rooms[3]!, list, networks).map(item => item.label.replace(/[\u2068\u2069]/g, ''))).toEqual([
    '“Bees” · This computer', '“Plans” · This computer', '“Plans” · Your computers (personal)', '“Plans” · studio (internal) · d', '“Plans” · studio (internal) · e',
  ])
  expect(targets(rooms[3]!, list, networks)[3]!.label).toContain('· \u2068studio\u2069 (internal)')
})
it('cuts a long title, so that it can’t push the network out of view, and tells two apart that then read the same', () => {
  const long = 'Porch · This computer and all that is said there'
  const label = (list: Room[]) => targets(rooms[3]!, list, networks).map(item => item.label.replace(/[\u2068\u2069]/g, ''))
  expect(label([room('d', studio, 'internal', { title: long })])).toEqual(['“Porch · This computer and all that is s…” · studio (internal)'])
  expect(label([room('d', studio, 'internal', { title: long }), room('e', studio, 'internal', { title: `${long}!` })])).toEqual(['d', 'e'].map(id => `“Porch · This computer and all that is s…” · studio (internal) · ${id}`))
})
it('counts what is left out as Radio does: all between but status changes', () => {
  const all = [message(1), message(2, { kind: 'status_set' }), message(3), message(4, { hidden: true }), message(7), message(8)]
  expect(leftOut([all[0]!, all[4]!], all)).toBe(4)
  expect(leftOut([all[2]!], all)).toBe(0)
  expect(leftOut([], all)).toBe(0)
})
it('names both rooms’ networks, the messages in order, and sends a note and the tick only when there are any', async () => {
  const fake = fixtureTransport({ quote_post: { ok: true, seq: 4 } })
  const plain = { note: '  ', assistantsMayRead: false }
  expect(await bringIn(fake, { id: 'swap', network: makers }, { messages: [7, 3] }, { id: 'garden', network: 'local' }, 'sam', plain)).toBe('posted')
  expect(await bringIn(fake, { id: 'swap', network: makers }, { result: true }, { id: 'queue', network: studio }, 'sam', { note: ' Look ', assistantsMayRead: true })).toBe('posted')
  const author = { kind: 'human', name: 'sam' }
  expect(fake.calls.map(call => call.request)).toEqual([
    { from: 'swap', from_network: makers, messages: [3, 7], room: 'garden', author },
    { from: 'swap', from_network: makers, result: true, room: 'queue', network: studio, author, note: 'Look', assistants_may_read: true },
  ])
})
it('tells a quote that waits from one that is written, and takes no other answer for either', async () => {
  const send = (answer: Record<string, unknown>) => bringIn(fixtureTransport({ quote_post: { ok: true, ...answer } }), { id: 'swap', network: makers }, { messages: [1] }, { id: 'garden', network: 'local' }, 'sam', { note: '', assistantsMayRead: false })
  expect(await send({ seq: 4 })).toBe('posted')
  expect(await send({ queued: true, post_id: 'x' })).toBe('queued')
  expect(await send({ confirming: true })).toBe('asked')
  for (const answer of [{}, { queued: true }, { seq: 'four' }, { confirming: 'yes' }]) await expect(send(answer)).rejects.toMatchObject({ kind: 'unreadable', op: 'quote_post' })
})
