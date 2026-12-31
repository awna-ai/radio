import { describe, expect, it } from 'vitest'
import { groupRooms, networkLabel, readNetworks, type Network } from '../src/networks'
import { readListed, readMessages, readPanel, readRoom, readStatus, roomKey, type Room } from '../src/rooms'
import { readResult } from '../src/results'
import { fixture, fixtureTransport } from './fake-transport'

const id = (letter: string) => letter.repeat(64)
const network = (letter: string, name: string, scope: string, extra = {}) => ({ id: id(letter), name, scope, state: 'member', work_together: false, ...extra })
const listed = (room: string, extra = {}) => ({ id: room, home: 'test-host', title: room, created: 1700000000, last_seq: 0, ...extra })
const known = (letter: string, name: string, scope: string): Network => ({ id: id(letter), name, scope, state: 'member', worksTogether: false, direct: false, full: false })

describe('networks', () => {
  it('reads each network Radio lists', async () => {
    const answer = { ok: true, shared: false, networks: [network('a', 'home', 'personal'), network('b', 'studio', 'internal', { work_together: true, direct_port: 7400, rooms_full: true })] }
    expect(await readNetworks(fixtureTransport({ network_list: answer }))).toEqual([
      known('a', 'home', 'personal'),
      { id: id('b'), name: 'studio', scope: 'internal', state: 'member', worksTogether: true, direct: true, port: 7400, full: true },
    ])
    expect(await readNetworks(fixtureTransport())).toEqual([])
  })
  it.each([{ networks: 'x' }, { networks: [null] }, ...['id', 'name', 'scope', 'state', 'work_together'].map(field => ({ networks: [{ ...network('a', 'home', 'personal'), [field]: 7 }] }))])('refuses an answer it cannot read: %j', async answer => {
    await expect(readNetworks(fixtureTransport({ network_list: { ok: true, ...answer } }))).rejects.toMatchObject({ op: 'network_list', kind: 'unreadable' })
  })
  it('tells apart two networks of one name, and names one it does not know by its id', () => {
    const networks = [known('a', 'home', 'personal'), known('b', 'studio', 'internal'), known('c', 'studio', 'external'), known('d', 'lab', 'internal')]
    expect(networkLabel(id('a'), networks)).toBe('Your computers')
    expect(networkLabel(id('b'), networks)).toBe('studio (bbbbbbbb)')
    expect(networkLabel(id('c'), networks)).toBe('studio (cccccccc)')
    expect(networkLabel(id('d'), networks)).toBe('lab')
    expect(networkLabel(id('e'), networks)).toBe('Network eeeeeeee')
    // A shared computer's later personal networks are other people's own.
    const theirs = { ...known('f', 'theirs', 'personal'), direct: true }
    expect(networkLabel(id('f'), [...networks, theirs])).toBe('theirs')
    expect(networkLabel(id('a'), [...networks, theirs])).toBe('Your computers')
  })
  it('groups rooms by network, the most trusted first', () => {
    const room = (network: string, scope: string, name = network) => ({ id: name, network, scope })
    const rooms = [room(id('e'), 'unknown'), room(id('c'), 'external'), room(id('b'), 'internal'), room(id('d'), 'internal'), room(id('a'), 'internal', 'shared'), room('local', 'local', 'x'), room('local', 'local', 'y')]
    const groups = groupRooms(rooms, [known('a', 'home', 'personal'), known('d', 'lab', 'internal'), known('b', 'studio', 'internal'), known('c', 'makers', 'external')])
    expect(groups.map(group => [group.label, group.scope, group.rooms.length])).toEqual([
      ['This computer', 'local', 2], ['Your computers', 'personal', 1], ['lab', 'internal', 1], ['studio', 'internal', 1], ['makers', 'external', 1], ['Network eeeeeeee', 'unknown', 1],
    ])
    expect(groups[0]!.network).toBeNull()
    expect(groups[1]!.network?.name).toBe('home')
  })
})

describe('rooms of a network', () => {
  const place = id('b')
  it('reads this computer’s own rooms apart, so no network’s rooms can crowd them out, and reads on only so far', async () => {
    const fake = fixtureTransport({ list_rooms: request => request?.networks
      ? { ok: true, rooms: Array.from({ length: 500 }, (_, i) => listed(`a-${String(i).padStart(3, '0')}-${request.after ?? ''}`, { network: place, scope: 'external' })) }
      : { ok: true, rooms: [listed('garden')] } })
    const { rooms, failed, more } = await readListed(fake)
    expect(rooms[0]).toMatchObject({ id: 'garden', network: 'local', scope: 'local' })
    expect(rooms).toHaveLength(501)
    expect(more).toBe(true)
    expect(fake.calls.filter(call => call.request?.networks)).toHaveLength(40)
    expect(failed).toBeNull()
  })
  it('takes the network, scope and linked network of each room, and lists a local one once', async () => {
    const fake = fixtureTransport({ list_rooms: request => ({ ok: true, rooms: [
      listed('garden', request?.networks ? { network: 'local', scope: 'local' } : {}),
      ...(request?.networks ? [listed('swap', { network: place, scope: 'external', shared_with: id('c') })] : []),
    ] }) })
    expect((await readListed(fake)).rooms.map(({ id, network, scope, sharedWith }) => ({ id, network, scope, sharedWith }))).toEqual([
      { id: 'garden', network: 'local', scope: 'local', sharedWith: undefined },
      { id: 'swap', network: place, scope: 'external', sharedWith: id('c') },
    ])
  })
  it('keeps this computer’s rooms when the networks’ cannot be read', async () => {
    const fake = fixtureTransport({ network_list: { ok: false, error: 'not allowed' }, list_rooms: request => request?.networks ? { ok: false, error: 'not allowed' } : { ok: true, rooms: [listed('garden')] } })
    expect(await readListed(fake)).toMatchObject({ rooms: [{ id: 'garden' }], networks: null, failed: 'not allowed' })
    await expect(readListed(fixtureTransport({ list_rooms: 'unreachable' }))).rejects.toMatchObject({ kind: 'unreachable' })
  })
  it('refuses a network room that says no network', async () => {
    const fake = fixtureTransport({ list_rooms: request => ({ ok: true, rooms: request?.networks ? [listed('swap', { network: undefined })] : [] }) })
    expect((await readListed(fake)).failed).toBe('Radio sent an answer this screen cannot read')
  })
  it('gives one id in two networks two keys', () => {
    const room = { id: 'garden' } as Room
    expect(roomKey({ ...room, network: 'local' })).toBe('garden')
    expect(roomKey({ ...room, network: place })).toBe(`${place}/garden`)
  })
  it('asks for a network’s room only by naming the opt-in, and takes no answer for another network’s', async () => {
    const reads: [string, (fake: ReturnType<typeof fixtureTransport>, network?: string) => Promise<unknown>][] = [
      ['read', (fake, network) => readMessages(fake, 'garden', 'sam', { network })],
      ['status', (fake, network) => readStatus(fake, 'garden', network)],
      ['deliberation_state', (fake, network) => readPanel(fake, 'garden', network)],
      ['deliberation_result', (fake, network) => readResult(fake, 'garden', network)],
    ]
    const answers: Record<string, Record<string, unknown>> = { read: fixture('09-read'), status: fixture('10-status'), deliberation_state: fixture('47-deliberation_state'), deliberation_result: fixture('50-deliberation_result') }
    for (const [op, read] of reads) {
      const right = fixtureTransport({ [op]: { ...answers[op], room_network: place, room_scope: 'internal' } })
      await read(right, place)
      expect(right.calls.at(-1)!.request, op).toMatchObject({ room: 'garden', networks: true })
      for (const answer of [answers[op]!, { ...answers[op], room_network: id('c') }]) {
        await expect(read(fixtureTransport({ [op]: answer }), place), op).rejects.toMatchObject({ kind: 'refused', message: 'the room is in another network' })
      }
      const local = fixtureTransport({ [op]: answers[op]! })
      await read(local)
      expect(local.calls.at(-1)!.request, op).not.toHaveProperty('networks')
    }
  })
  it('reads who wrote a message, what a moderator hid and what Radio notes', async () => {
    const message = fixture('09-read').messages[0]
    const participant = { fingerprint: 'b71e03d9b71e03d9', name: 'Mara', vouched_by: id('f'), duplicate_name: true, same_fingerprint: true, network: id('c') }
    const answer = { ok: true, room_network: place, note: 'Room note.', messages: [
      { ...message, seq: 1, participant, note: 'Message note.' },
      { ...message, seq: 2, hidden: true, author: { kind: 'hidden', name: 'Hidden' }, body: 'A moderator hid this message.' },
    ] }
    const { messages, note } = await readRoom(fixtureTransport({ read: answer }), 'garden', 'sam', { network: place })
    expect(note).toBe('Room note.')
    expect(messages[0]).toMatchObject({ note: 'Message note.', participant: { fingerprint: 'b71e03d9b71e03d9', name: 'Mara', vouched: true, duplicateName: true, sameFingerprint: true, network: id('c') } })
    expect(messages[0]).not.toHaveProperty('hidden')
    expect(messages[1]).toMatchObject({ hidden: true })
  })
  it.each([{ participant: { fingerprint: 7 } }, { participant: null }, { hidden: 'yes' }, { note: 7 }])('refuses a message it would show without its warning: %j', async extra => {
    const message = { ...fixture('09-read').messages[0], ...extra }
    await expect(readMessages(fixtureTransport({ read: { ok: true, messages: [message] } }), 'garden', 'sam')).rejects.toMatchObject({ kind: 'unreadable' })
  })
})
