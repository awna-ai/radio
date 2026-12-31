import { describe, expect, it } from 'vitest'
import { createRoom, readRooms, readMessages, readRoom, readStatus, readPanel, postAsPerson } from '../src/rooms'
import { fixture, fixtureTransport } from './fake-transport'

const reader = { kind: 'human', name: 'sam' }
const garden = { id: 'garden', network: 'local' }
describe('room readers', () => {
  it('reads the recorded rooms', async () => {
    expect(await readRooms(fixtureTransport({ list_rooms: fixture('08-list_rooms') }))).toEqual([
      { id: 'garden', home: 'test-host', title: 'Garden', created: 1700000000, lastSeq: 4, network: 'local', scope: 'local' },
      { id: 'test-host', home: 'test-host', title: 'Room on test-host', created: 1700000000, lastSeq: 0, network: 'local', scope: 'local' },
    ])
  })
  it('pages with the last id and stops after ten pages', async () => {
    const page = { ok: true, rooms: Array.from({ length: 500 }, (_, i) => ({ ...fixture('08-list_rooms').rooms[0], id: String(i) })) }
    const fake = fixtureTransport({ list_rooms: request => request?.after ? { ...page, rooms: [page.rooms[0]] } : page })
    expect(await readRooms(fake)).toHaveLength(501)
    expect(fake.calls).toEqual([{ op: 'list_rooms', request: { limit: 500 } }, { op: 'list_rooms', request: { limit: 500, after: '499' } }])
    const full = fixtureTransport({ list_rooms: page })
    expect(await readRooms(full)).toHaveLength(5000)
    expect(full.calls).toHaveLength(10)
  })
  it.each(['id', 'last_seq'])('refuses an unreadable room field %s', async field => {
    const answer = fixture('08-list_rooms')
    if (field === 'id') delete answer.rooms[0].id
    else answer.rooms[0].last_seq = '4'
    await expect(readRooms(fixtureTransport({ list_rooms: answer }))).rejects.toMatchObject({ op: 'list_rooms', kind: 'unreadable' })
  })
  it('reads messages and sends only the given cursor and limit', async () => {
    const fake = fixtureTransport()
    const messages = await readMessages(fake, 'garden', 'sam')
    expect(messages[0]).toEqual({ seq: 1, kind: 'post', authorHost: 'test-host', author: { kind: 'helper', name: 'juniper' }, body: 'Hello garden', sentAt: 1700000000 })
    await readMessages(fake, 'garden', 'sam', { since: 4, limit: 1 })
    expect(fake.calls).toEqual([{ op: 'read', request: { room: 'garden', reader } }, { op: 'read', request: { room: 'garden', reader, since: 4, limit: 1 } }])
  })
  it('reads status lines', async () => {
    expect(await readStatus(fixtureTransport(), 'garden')).toEqual([{ key: 'plan', line: 'Plant seeds', setBy: { kind: 'human', name: 'sam' }, setAt: 1700000000 }])
  })
  it('reads panels and distinguishes a plain room from other refusals', async () => {
    expect(await readPanel(fixtureTransport(), 'council')).toEqual({ kind: 'list', n: 2, round: 0, seats: [{ kind: 'helper', name: 'juniper' }, { kind: 'helper', name: 'fern' }], posted: [{ kind: 'helper', name: 'juniper' }], outcome: 'open', expired: false, turns: [{ round: 1, seqs: [1] }] })
    expect(await readPanel(fixtureTransport({ deliberation_state: fixture('52-deliberation_state_plain_room') }), 'garden')).toBeNull()
    await expect(readPanel(fixtureTransport({ deliberation_state: { ok: false, error: 'no such room' } }), 'garden')).rejects.toMatchObject({ kind: 'refused', message: 'no such room' })
  })
  it('posts exactly what the person typed and carries a refusal', async () => {
    const fake = fixtureTransport({ post: fixture('04-post') })
    await expect(postAsPerson(fake, garden, 'sam', ' Hi ')).resolves.toBe('posted')
    expect(fake.calls).toEqual([{ op: 'post', request: { room: 'garden', author: { kind: 'human', name: 'sam' }, body: ' Hi ' } }])
    await expect(postAsPerson(fixtureTransport({ post: fixture('12-post_refused') }), garden, 'sam', 'Hi')).rejects.toMatchObject({ kind: 'refused', message: 'not a member' })
  })
})

it.each([
  ['list_rooms', 'rooms', '08-list_rooms', 'created', Infinity],
  ['list_rooms', 'rooms', '08-list_rooms', 'created', '1'],
  ['list_rooms', 'rooms', '08-list_rooms', 'last_seq', -1],
  ['read', 'messages', '09-read', 'seq', 1.5],
  ['read', 'messages', '09-read', 'seq', -1],
  ['read', 'messages', '09-read', 'sent_at', NaN],
  ['read', 'messages', '09-read', 'author_host', undefined],
  ['read', 'messages', '09-read', 'author', { kind: 'helper' }],
  ['status', 'status', '10-status', 'set_at', Infinity],
  ['status', 'status', '10-status', 'set_by', { name: 'sam' }],
] as const)('refuses the unreadable %s field %s from %s at %s', async (op, array, name, field, value) => {
  const answer = fixture(name)
  answer[array][0][field] = value
  const fake = fixtureTransport({ [op]: answer })
  const result = op === 'list_rooms' ? readRooms(fake) : op === 'read' ? readMessages(fake, 'garden', 'sam') : readStatus(fake, 'garden')
  await expect(result).rejects.toMatchObject({ op, kind: 'unreadable', message: 'Radio sent an answer this screen cannot read' })
})
it.each([['round', -1], ['seats', [{}]], ['posted', 'wrong'], ['expired', 'false'], ['kind', undefined], ['outcome', undefined]])('refuses an unreadable panel field %s', async (field, value) => {
  const answer = fixture('47-deliberation_state'); answer.deliberation[field as string] = value
  await expect(readPanel(fixtureTransport({ deliberation_state: answer }), 'council')).rejects.toMatchObject({ op: 'deliberation_state', kind: 'unreadable' })
})

it('takes only the first five hundred rooms from an oversized page and ends paging', async () => {
  const room = fixture('08-list_rooms').rooms[0]
  const fake = fixtureTransport({ list_rooms: { ok: true, rooms: Array.from({ length: 501 }, (_, i) => ({ ...room, id: String(i) })) } })
  const rooms = await readRooms(fake)
  expect(rooms).toHaveLength(500)
  expect(rooms[0].id).toBe('0')
  expect(rooms.at(-1)!.id).toBe('499')
  expect(fake.calls).toHaveLength(1)
})
it.each([[{}, 50], [{ since: 0 }, 500], [{ limit: 2 }, 2], [{ since: 0, limit: 1 }, 1]])('keeps only the newest messages requested with %j', async (options, limit) => {
  const message = fixture('09-read').messages[0]
  const fake = fixtureTransport({ read: { ok: true, messages: Array.from({ length: 501 }, (_, i) => ({ ...message, seq: i + 1 })) } })
  const messages = await readMessages(fake, 'garden', 'sam', options)
  expect(messages).toHaveLength(limit)
  expect(messages[0].seq).toBe(502 - limit)
  expect(messages.at(-1)!.seq).toBe(501)
})

it('takes a post that waits for its room’s home as sent, and one Radio asks about as asked', async () => {
  const at = { id: 'swap', network: 'a' }
  const answered = (answer: Record<string, unknown>) => postAsPerson(fixtureTransport({ post: { ok: true, ...answer } }), at, 'sam', 'Hi')
  await expect(answered({ queued: true, post_id: '0'.repeat(32) })).resolves.toBe('posted')
  await expect(answered({ confirming: true })).resolves.toBe('asked')
  for (const answer of [{}, { queued: true }, { held: true, held_id: 'x' }, { confirming: 'yes' }]) await expect(answered(answer)).rejects.toMatchObject({ kind: 'unreadable' })
})
const entry = { kind: 'post', post_id: '1', author_host: 'x', author: reader, body: 'Hi', sent_at: 1700000000, seq: null, delivered_at: null, unreachable: false }
it('reads what waits for a room’s home, and an entry of an older Radio, which says no kind', async () => {
  const { kind: _, ...older } = entry
  const read = await readRoom(fixtureTransport({ read: { ok: true, messages: [], outbox: [older, { ...entry, seq: 3 }, { ...entry, seq: 3, unreachable: true, kind: 'status_set', key: 'mood' }] } }), 'garden', 'sam')
  const read1 = { id: '1', kind: 'post', author: reader, body: 'Hi', sentAt: 1700000000 }
  expect(read.outbox).toEqual([{ ...read1, state: 'waiting' }, { ...read1, state: 'delivered' }, { ...read1, kind: 'status_set', key: 'mood', state: 'unreachable' }])
  expect((await readRoom(fixtureTransport({ read: { ok: true, messages: [] } }), 'garden', 'sam')).outbox).toEqual([])
})
it.each([['post_id', 1], ['kind', 1], ['body', undefined], ['sent_at', '1'], ['key', 1], ['unreachable', undefined], ['seq', 'x'], ['author', { name: 'sam' }]])('refuses a waiting entry whose %s is %j', async (field, value) => {
  await expect(readRoom(fixtureTransport({ read: { ok: true, messages: [], outbox: [{ ...entry, [field]: value }] } }), 'garden', 'sam')).rejects.toMatchObject({ kind: 'unreadable' })
})
it('refuses an outbox that is no list', async () => { await expect(readRoom(fixtureTransport({ read: { ok: true, messages: [], outbox: {} } }), 'garden', 'sam')).rejects.toMatchObject({ kind: 'unreadable' }) })
const porch = { id: 'porch', network: 'local' }
it('opens a room with exactly the typed id and title', async () => {
  const fake = fixtureTransport({ create_room: fixture('03-create_room') })
  await expect(createRoom(fake, porch, 'Porch')).resolves.toBe('opened')
  expect(fake.calls).toEqual([{ op: 'create_room', request: { room: 'porch', title: 'Porch' } }])
})
it('carries the refusal when the room already exists', async () => {
  await expect(createRoom(fixtureTransport({ create_room: fixture('16-create_room_existing') }), porch, 'Porch'))
    .rejects.toMatchObject({ name: 'RadioError', kind: 'refused', message: 'the room already exists' })
})
