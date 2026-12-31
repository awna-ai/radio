import { flushPromises, mount } from '@vue/test-utils'
import { afterEach, beforeEach, expect, it, vi } from 'vitest'
import RadioScreen from '../src/RadioScreen.vue'
import { cameOf } from '../src/posting'
import { radioTransport } from '../src/transport'
import { fixture, fixtureTransport } from './fake-transport'

const words = { deliberations: 'Panels', deliberation: 'Panel', thisComputer: 'this computer', person: 'sam' }
const id = (letter: string) => letter.repeat(64)
const [home, studio, makers, library] = ['a', 'b', 'c', 'd'].map(id) as [string, string, string, string]
const network = (at: string, name: string, scope: string, extra = {}) => ({ id: at, name, scope, state: 'member', work_together: false, ...extra })
const networks = [network(home, 'home', 'personal'), network(studio, 'studio', 'internal'), network(makers, 'makers', 'external'), network(library, 'library', 'external')]
const room = (name: string, at: string, scope: string, extra = {}) => ({ id: name, home: 'test-host', title: name, created: 1700000000, last_seq: 0, network: at, scope, ...extra })
const rooms = () => [room('garden', 'local', 'local'), room('handoff', home, 'personal'), room('queue', studio, 'internal'), room('swap', makers, 'external')]
const now = 1_800_000_000
const mounted: ReturnType<typeof mount>[] = []
beforeEach(() => { localStorage.clear(); vi.useFakeTimers(); vi.setSystemTime(now * 1000 + 700) })
afterEach(() => { mounted.splice(0).forEach(w => w.unmount()); vi.useRealTimers() })

const human = { kind: 'human', name: 'sam' }
const post = (seq: number, body: string, extra = {}) => ({ seq, kind: 'post', author_host: 'test-host', author: human, body, sent_at: now, delivered_at: null, ...extra })
const waiting = (body: string, extra = {}) => ({ kind: 'post', post_id: '0'.repeat(31) + '1', author_host: 'test-host', author: human, body, sent_at: now, seq: null, delivered_at: null, unreachable: false, ...extra })

interface Held { messages: Record<string, Record<string, unknown>[]>; outbox: Record<string, Record<string, unknown>[]>; rooms: Record<string, any>[] }
function radio(held: Partial<Held> = {}, overrides: Parameters<typeof fixtureTransport>[0] = {}) {
  const has: Held = { messages: {}, outbox: {}, rooms: rooms(), ...held }
  const labels = (request: Record<string, unknown> | undefined) => {
    const at = has.rooms.find(item => item.id === request?.room)
    return request?.networks ? { room_network: at?.network, room_scope: at?.scope } : {}
  }
  return { has, fake: fixtureTransport({
    network_list: { ok: true, shared: false, networks },
    list_rooms: request => ({ ok: true, rooms: request?.networks ? has.rooms : has.rooms.filter(item => item.network === 'local').map(({ network, scope, ...item }) => item) }),
    read: request => {
      const name = String(request?.room)
      return { ok: true, messages: (has.messages[name] ?? []).filter(message => Number(message.seq) > Number(request?.since ?? 0)), ...(has.outbox[name] ? { outbox: has.outbox[name] } : {}), ...labels(request) }
    },
    status: request => ({ ok: true, status: [], ...labels(request) }),
    deliberation_state: fixture('52-deliberation_state_plain_room'),
    network_participant_list: { ok: true, network_participants: [
      { computer: id('1'), participant: { fingerprint: '1'.repeat(16), name: 'Mara' } }, { computer: id('2'), own: true, participant: { fingerprint: '2'.repeat(16), name: 'Jordan' } },
    ] },
    post: request => request?.network === undefined || request.network === home ? { ok: true, seq: 1 } : { ok: true, confirming: true },
    create_room: request => request?.network === undefined || request.network === home ? { ok: true } : { ok: true, confirming: true },
    ...overrides,
  }) }
}
type Fake = ReturnType<typeof radio>['fake']
function screen(fake: Fake) {
  const w = mount(RadioScreen, { props: { words }, global: { provide: { [radioTransport.key as symbol]: fake } } })
  mounted.push(w)
  return w
}
type Screen = ReturnType<typeof screen>
async function pick(w: Screen, name: string) { await w.findAll('.list-group-item').find(item => item.text().includes(name))!.trigger('click'); await flushPromises() }
async function open(fake: Fake, name: string) { const w = screen(fake); await flushPromises(); await pick(w, name); return w }
async function write(w: Screen, body: string) {
  await w.get('textarea').setValue(body)
  await w.findAll('button').find(button => button.text() === 'Send' || button.text() === 'Interject')!.trigger('click'); await flushPromises()
}
async function tick() { await vi.advanceTimersByTimeAsync(5000); await flushPromises() }
const sentTo = (fake: Fake, op: string) => fake.calls.filter(call => call.op === op).map(call => call.request)
const hint = (w: Screen) => w.get('.col-lg-8 .card-footer .form-hint').text().replace(/\s+/g, ' ')
const typed = (w: Screen) => (w.get('textarea').element as HTMLTextAreaElement).value

it('posts into a room of another of the person’s computers, naming the network, and clears the box', async () => {
  const { fake } = radio()
  const w = await open(fake, 'handoff')
  await write(w, 'On my way')
  expect(sentTo(fake, 'post')).toEqual([{ room: 'handoff', author: human, body: 'On my way', networks: true, network: home }])
  expect(typed(w)).toBe('')
  expect(w.find('[role=status]').exists()).toBe(false)
})
it('names no network for a room of this computer, as before', async () => {
  const { fake } = radio()
  const w = await open(fake, 'garden')
  await write(w, 'Hello')
  expect(sentTo(fake, 'post')).toEqual([{ room: 'garden', author: human, body: 'Hello' }])
})
it('keeps the text and says Radio asks first, until the post stands in the room', async () => {
  const { fake, has } = radio()
  const w = await open(fake, 'swap')
  await write(w, 'Anyone have greens?')
  expect(sentTo(fake, 'post')[0]).toMatchObject({ room: 'swap', networks: true, network: makers })
  expect(typed(w)).toBe('Anyone have greens?')
  expect(w.get('.card-footer [role=status]').text()).toBe('Radio asks you about this in its own alert, for two minutes once it shows. Nothing is sent until you choose Post there, and your words stay here while this view is open. If Radio no longer asks and they aren\'t in the room, send them again.')
  await tick()
  expect(typed(w)).toBe('Anyone have greens?')
  has.messages.swap = [post(1, 'Anyone have greens?', { participant: { fingerprint: '2'.repeat(16) } })]
  await tick()
  expect(typed(w)).toBe('')
  expect(w.find('.card-footer [role=status]').exists()).toBe(false)
})
it('keeps the text when somebody else posts the same words', async () => {
  const { fake, has } = radio()
  const w = await open(fake, 'swap')
  await write(w, 'Yes')
  has.messages.swap = [post(1, 'Yes', { author: { kind: 'person', name: 'mara' }, participant: { fingerprint: '1'.repeat(16), name: 'Mara' } })]
  await tick()
  expect(typed(w)).toBe('Yes')
  expect(w.find('.card-footer [role=status]').exists()).toBe(true)
  has.messages.swap.push(post(2, 'Yes', { author: { kind: 'person', name: 'person' }, participant: { fingerprint: '2'.repeat(16), name: 'Jordan' } }))
  await tick()
  expect(typed(w)).toBe('')
})
it('knows its post in a personal room shared with another network, kept on another of the person’s computers', async () => {
  const shared = [room('garden', 'local', 'local'), room('plans', home, 'internal', { shared_with: studio })]
  const { fake, has } = radio({ rooms: shared }, { post: { ok: true, confirming: true } })
  const w = await open(fake, 'plans')
  await write(w, 'Yes')
  has.messages.plans = [post(1, 'Yes', { author: { kind: 'person', name: 'mara' }, participant: { fingerprint: '1'.repeat(16), network: studio } })]
  await tick()
  expect(typed(w)).toBe('Yes')
  has.messages.plans.push(post(2, 'Yes', { author: { kind: 'person', name: 'person' }, participant: { fingerprint: '4'.repeat(16), network: home } }))
  await tick()
  expect(typed(w)).toBe('')
})
it('asks again which computer this is after Radio failed to say, in a room and in a deliberation', async () => {
  for (const at of ['swap', 'council']) {
    let busy = true
    const { fake } = radio(at === 'swap' ? {} : council, { ...(at === 'swap' ? {} : panel), network_participant_list: () => busy ? { ok: false, error: 'busy' }
      : { ok: true, network_participants: [{ computer: id('2'), own: true, participant: { fingerprint: '2'.repeat(16), name: 'Jordan' } }] } })
    const w = await open(fake, at)
    expect(hint(w)).toContain('from this computer, in makers')
    busy = false; await tick(); await tick()
    expect(hint(w)).toContain('from “Jordan”')
    const asked = sentTo(fake, 'network_participant_list').length
    await tick()
    expect(sentTo(fake, 'network_participant_list')).toHaveLength(asked)
  }
})
it('asks which computer this is once the networks can be read, and not again when Radio finds none', async () => {
  let busy = true
  const { fake } = radio({}, { network_list: () => busy ? { ok: false, error: 'busy' } : { ok: true, networks }, network_participant_list: { ok: true, network_participants: [] } })
  const w = await open(fake, 'swap')
  expect(sentTo(fake, 'network_participant_list')).toHaveLength(0)
  busy = false; await tick(); await tick()
  expect(sentTo(fake, 'network_participant_list')).toHaveLength(1)
  await tick()
  expect(hint(w)).toContain('from this computer, in makers')
  expect(sentTo(fake, 'network_participant_list')).toHaveLength(1)
})
it('asks again after a room was opened again while Radio couldn’t say', async () => {
  let answer: Record<string, unknown> = { ok: true, network_participants: [] }
  const w = await open(radio({}, { network_participant_list: () => answer }).fake, 'swap')
  await pick(w, 'garden')
  answer = { ok: false, error: 'busy' }
  await pick(w, 'swap')
  answer = { ok: true, network_participants: [{ computer: id('2'), own: true, participant: { fingerprint: '2'.repeat(16), name: 'Jordan' } }] }
  await tick(); await tick()
  expect(hint(w)).toContain('from “Jordan”')
})
it('doesn’t ask which computer this is twice at a time', async () => {
  const { fake } = radio({}, { network_participant_list: () => new Promise<never>(() => {}) })
  const w = await open(fake, 'swap')
  await pick(w, 'garden')
  await pick(w, 'swap')
  expect(sentTo(fake, 'network_participant_list')).toHaveLength(1)
})
it('takes the text out of the box once it waits for the computer that keeps the room', async () => {
  const { fake, has } = radio()
  const w = await open(fake, 'queue')
  await write(w, 'Hello')
  has.outbox.queue = [waiting('Hello')]
  await tick()
  expect(typed(w)).toBe('')
  expect(w.get('.chat-bubble-me').text()).toContain('Sent, not delivered yet')
})
it.each(['queue', 'council'])('keeps the text of a post Radio gave up on, and no longer says Radio asks, until it arrives late, in %s', async at => {
  const { fake, has } = radio(at === 'queue' ? {} : council, at === 'queue' ? {} : panel)
  const w = await open(fake, at)
  await write(w, 'Hello')
  expect(w.find('.card-footer [role=status]').exists()).toBe(true)
  has.outbox[at] = [waiting('Hello', { unreachable: true })]
  await tick()
  expect(typed(w)).toBe('Hello')
  expect(w.find('.card-footer [role=status]').exists()).toBe(false)
  expect(w.get('.col-lg-8').text()).toContain('look for it before you send it again')
  has.outbox[at] = []; has.messages[at] = [post(1, 'Hello')]
  await tick()
  expect(typed(w)).toBe('')
})
it('keeps what the person wrote since, when an asked text arrives', async () => {
  const { fake, has } = radio()
  const w = await open(fake, 'queue')
  await write(w, 'Hello')
  await w.get('textarea').setValue('Hello again')
  expect(w.find('.card-footer [role=status]').exists()).toBe(false)
  has.messages.queue = [post(1, 'Hello')]
  await tick()
  expect(typed(w)).toBe('Hello again')
})
it('keeps a room’s asked text while the person is in another room', async () => {
  const { fake } = radio()
  const w = await open(fake, 'swap')
  await write(w, 'Greens?')
  await pick(w, 'garden')
  expect(typed(w)).toBe('')
  expect(w.find('.card-footer [role=status]').exists()).toBe(false)
  await pick(w, 'swap')
  expect(typed(w)).toBe('Greens?')
  expect(w.find('.card-footer [role=status]').exists()).toBe(true)
})
it('tells an old post of the same words from the one Radio asks about', () => {
  const asked = { body: 'Yes ❤️\u200b', at: now }
  const message = (extra = {}) => ({ seq: 1, kind: 'post', authorHost: 'x', author: human, body: 'Yes ❤', sentAt: now, ...extra })
  const read = (...messages: ReturnType<typeof message>[]) => ({ messages, outbox: [] })
  const nobody = { network: makers, personal: false }
  expect(cameOf(asked, read(message()), nobody)).toBe('arrived')
  // Another computer's copy of the room gives the person here the kind of any person, so whose computer wrote it tells them apart.
  const key = { fingerprint: '2'.repeat(16), vouched: false, duplicateName: false }
  const own = { network: makers, personal: false, own: key }
  const person = (fingerprint: string) => message({ author: { kind: 'person', name: 'person' }, participant: { ...key, fingerprint } })
  expect(cameOf(asked, read(person('2'.repeat(16))), own)).toBe('arrived')
  expect(cameOf(asked, read(person('3'.repeat(16))), own)).toBe(null)
  expect(cameOf(asked, read(person('2'.repeat(16))), nobody)).toBe(null)
  const unnamed = read(message({ author: { kind: 'person', name: 'person' } }))
  expect(cameOf(asked, unnamed, own)).toBe(null)
  expect(cameOf(asked, unnamed, nobody)).toBe(null)
  // Every computer of the personal network is the person's, and Radio lists no names there.
  const among = (network: string) => read(message({ author: { kind: 'person', name: 'person' }, participant: { ...key, network } }))
  expect(cameOf(asked, among(home), { network: home, personal: true })).toBe('arrived')
  expect(cameOf(asked, among(makers), { network: home, personal: true })).toBe(null)
  expect(cameOf(asked, unnamed, { network: home, personal: true })).toBe(null)
  // What waits is this computer's, but may be an assistant's here.
  const waits = (kind: string, state: 'waiting' | 'delivered' | 'unreachable' = 'waiting') => ({ messages: [], outbox: [{ id: '1', kind: 'post', author: { kind, name: 'sam' }, body: 'Yes ❤', sentAt: now, state }] })
  expect(cameOf(asked, waits('human'), nobody)).toBe('arrived')
  expect(cameOf(asked, waits('helper'), nobody)).toBe(null)
  expect(cameOf(asked, waits('human', 'delivered'), nobody)).toBe('arrived')
  expect(cameOf(asked, waits('human', 'unreachable'), nobody)).toBe('unreachable')
  expect(cameOf(asked, waits('helper', 'unreachable'), nobody)).toBe(null)
  // One that arrived late after all stands in the room.
  expect(cameOf(asked, { ...waits('human', 'unreachable'), messages: [message()] }, nobody)).toBe('arrived')
  expect(cameOf(asked, read(message({ sentAt: now - 1 })), own)).toBe(null)
  expect(cameOf(asked, read(message({ body: 'Yes' })), own)).toBe(null)
  expect(cameOf(asked, read(message({ kind: 'status_set' })), own)).toBe(null)
  expect(cameOf(asked, read(message({ author: { kind: 'helper', name: 'sam' } })), own)).toBe(null)
  expect(cameOf(asked, read(), own)).toBe(null)
})
it('says who the person posts as, and what an external network sees', async () => {
  const w = await open(radio().fake, 'queue')
  expect(hint(w)).toBe("You post as “sam” from “Jordan”, this computer's name in studio. Radio asks you first, in its own alert.")
  await pick(w, 'swap')
  expect(hint(w)).toBe("You post as “sam” from “Jordan”, this computer's name in makers. Radio asks you first, in its own alert. People there see that, and this network's own key, never your other networks.")
  await pick(w, 'handoff')
  expect(hint(w)).toBe('You post as yourself, and all of your computers in this network show it. Each assistant reads it before its next reply.')
  await pick(w, 'garden')
  expect(hint(w)).toBe('You post as yourself. Each assistant reads it before its next reply.')
})
it('says so where this computer has no name, and where Radio doesn’t tell it', async () => {
  const none = await open(radio({}, { network_participant_list: { ok: true, network_participants: [{ computer: id('2'), own: true, participant: { fingerprint: '2'.repeat(16) } }] } }).fake, 'queue')
  expect(hint(none)).toContain('You post as “sam” from this computer, which has no name in studio.')
  const refused = await open(radio({}, { network_participant_list: { ok: false, error: 'busy' } }).fake, 'queue')
  expect(hint(refused)).toContain('You post as “sam” from this computer, in studio.')
})
it('shows the name this computer took since, when a room is opened again', async () => {
  let name = 'Jordan'
  const w = await open(radio({}, { network_participant_list: () => ({ ok: true, network_participants: [{ computer: id('2'), own: true, participant: { fingerprint: '2'.repeat(16), name } }] }) }).fake, 'queue')
  name = 'Robin'
  await pick(w, 'garden')
  await pick(w, 'queue')
  expect(hint(w)).toContain('from “Robin”')
})
it('finds this computer among a large network’s, and stops asking in a very large one', async () => {
  const page = Array.from({ length: 1000 }, (_, i) => ({ computer: i.toString(16).padStart(64, '0'), participant: { fingerprint: '3'.repeat(16) } }))
  const own = { computer: id('9'), own: true, participant: { fingerprint: '9'.repeat(16), name: 'Jordan' } }
  const { fake } = radio({}, { network_participant_list: request => ({ ok: true, network_participants: request?.after ? [own] : page }) })
  expect(hint(await open(fake, 'queue'))).toContain('from “Jordan”')
  expect(sentTo(fake, 'network_participant_list')).toEqual([{ network: studio, limit: 1000 }, { network: studio, limit: 1000, after: page[999]!.computer }])
  const huge = radio({}, { network_participant_list: { ok: true, network_participants: page } }).fake
  expect(hint(await open(huge, 'queue'))).toContain('from this computer, in studio')
  expect(sentTo(huge, 'network_participant_list')).toHaveLength(10)
})
it('names the network a room is shared with', async () => {
  const shared = [room('garden', 'local', 'local'), room('swap', makers, 'external', { shared_with: library })]
  expect(hint(await open(radio({ rooms: shared }).fake, 'swap'))).toContain('People in library read it too.')
})
it('asks first in a personal room shared with a linked network', async () => {
  const w = await open(radio({ rooms: [room('garden', 'local', 'local'), room('handoff', home, 'internal', { shared_with: studio })] }).fake, 'handoff')
  expect(hint(w)).toBe('You post as “sam” from this computer, in Your computers. Radio asks you first, in its own alert. People in studio read it too.')
})
it('gives a refusal in plain words and keeps the text', async () => {
  const w = await open(radio({}, { post: { ok: false, error: 'a moderator muted this computer in that room' } }).fake, 'swap')
  await write(w, 'Hello')
  expect(w.get('.invalid-feedback').text()).toBe("A moderator muted this computer in this room, so you can't post here now.")
  expect(typed(w)).toBe('Hello')
  expect(w.find('.card-footer [role=status]').exists()).toBe(false)
})
it('keeps a network’s name apart from the words of a refusal', async () => {
  const w = await open(radio({}, { post: { ok: false, error: 'that network was left' }, create_room: { ok: false, error: 'that network was left' } }).fake, 'swap')
  await write(w, 'Hello')
  expect(w.get('.invalid-feedback').text()).toBe('This computer left \u2068makers\u2069, so nothing can be written there.')
  await newRoom(w, 'Tools', studio)
  expect(form(w).get('.invalid-feedback').text()).toBe('This computer left \u2068studio\u2069, so nothing can be written there.')
})
it('takes an answer that says neither posted, waiting nor asking for no answer', async () => {
  const w = await open(radio({}, { post: { ok: true, held: true, held_id: 'x' } }).fake, 'swap')
  await write(w, 'Hello')
  expect(w.get('.invalid-feedback').text()).toBe("Radio's answer couldn't be read; check the room before sending again.")
})
it('offers no box in a network Radio doesn’t list, was left or removed this computer', async () => {
  for (const [list, said] of [
    [[], "Radio doesn't list this room's network, so the room is read only here."],
    [[network(makers, 'makers', 'external', { state: 'left' })], 'This computer left \u2068makers\u2069, so its rooms are read only here.'],
    [[network(makers, 'makers', 'external', { state: 'other' })], "Radio doesn't list this room's network, so the room is read only here."],
  ] as const) {
    const w = await open(radio({}, { network_list: { ok: true, networks: [...list] } }).fake, 'swap')
    expect(w.find('textarea').exists()).toBe(false)
    expect(w.get('.col-lg-8 .card-footer').text()).toBe(said)
  }
})
it('shows what waits, what was delivered and what can’t reach the room, after the messages', async () => {
  const { fake } = radio({ messages: { swap: [post(1, 'First')] }, outbox: { swap: [
    waiting('Waits'), waiting('Arrived', { seq: 2, delivered_at: now }), waiting('Lost', { unreachable: true }),
    waiting('Ready', { kind: 'status_set', key: 'mood', author: { kind: 'helper', name: 'fern' } }), waiting('mood', { kind: 'status_clear', key: 'mood' }), waiting('A quote.', { kind: 'quote' }),
    waiting('From fern', { author: { kind: 'helper', name: 'fern' } }),
  ] } })
  const w = await open(fake, 'swap')
  const bubbles = w.findAll('.chat-bubble').map(bubble => bubble.text().replace(/\s+/g, ' '))
  expect(bubbles[0]).toContain('First')
  expect(bubbles[1]).toContain('Waits'); expect(bubbles[1]).toContain('Sent, not delivered yet')
  expect(bubbles[2]).toContain('Arrived'); expect(bubbles[2]).toMatch(/Delivered$/)
  expect(bubbles[3]).toContain('Lost'); expect(bubbles[3]).toContain("Room unreachable. Radio doesn't send this again, but it may still have arrived: look for it before you send it again.")
  expect(bubbles[4]).toContain('fern · helper'); expect(bubbles[4]).toContain('Sent, not delivered yet')
  expect(w.findAll('.chat-bubble-me')).toHaveLength(4)
  expect(w.findAll('.chat-bubbles > .text-center').map(line => line.text().replace(/\s+/g, ' '))).toEqual([
    'fern · helper set mood: Ready · Sent, not delivered yet', 'You cleared mood · Sent, not delivered yet', 'You brought in a quote · Sent, not delivered yet',
  ])
})
it('draws the newest that wait where very many do, and counts the rest', async () => {
  const w = await open(radio({ outbox: { swap: Array.from({ length: 60 }, (_, i) => waiting(`Post ${i}.`, { post_id: String(i).padStart(32, '0') })) } }).fake, 'swap')
  expect(w.findAll('.chat-bubble')).toHaveLength(50)
  expect(w.get('.chat-bubble').text()).toContain('Post 10.')
  expect(w.get('.chat-bubbles .text-center').text()).toBe('10 earlier ones from this computer are not shown.')
})
it('says a full network takes no post', async () => {
  const full = [network(makers, 'makers', 'external', { rooms_full: true })]
  const w = await open(radio({}, { network_list: { ok: true, networks: full } }).fake, 'swap')
  expect(w.get('.col-lg-8 .card').text()).toContain('so new messages don’t arrive and nothing can be written there.')
})
it('drops the outbox of the room before when another is opened, though that one can’t be read', async () => {
  const w = await open(radio({}, { read: request => request?.room === 'swap'
    ? { ok: true, messages: [], outbox: [waiting('Waits')], room_network: makers, room_scope: 'external' } : { ok: false, error: 'busy' } }).fake, 'swap')
  expect(w.text()).toContain('Waits')
  await pick(w, 'garden')
  expect(w.text()).not.toContain('Waits')
})

/** A post into `at` on its way until `finish`. While `lost`, the list of rooms can't be read. */
async function posting(at: string, body: string) {
  let lost = false
  const answers: ((answer: Record<string, unknown>) => void)[] = []
  const { fake, has } = radio({}, { post: () => new Promise(resolve => { answers.push(resolve) }) })
  const list = fake.call
  fake.call = (op, request) => op === 'list_rooms' && lost ? Promise.resolve({ ok: false, error: 'busy' }) : list.call(fake, op, request)
  const w = await open(fake, at)
  await write(w, body)
  const send = () => w.findAll('button').find(button => button.text() === 'Send')!
  return { w, fake, has, send, finish: async (answer: Record<string, unknown>) => { answers.shift()!(answer); await flushPromises() },
    /** Answers the post of that place in the order they were sent. */
    answer: async (at: number, answer: Record<string, unknown>) => { answers[at]!(answer); await flushPromises() },
    lose: async () => { lost = true; await tick() }, back: async () => { lost = false; await tick() } }
}
type Posting = Awaited<ReturnType<typeof posting>>
/** The two ways the box goes away and comes back while a post is on its way. */
const away: [string, (at: Posting) => Promise<void>, (at: Posting) => Promise<void>][] = [
  ['a failed read', async ({ w, lose }) => { await lose(); expect(w.find('textarea').exists()).toBe(false) }, ({ back }) => back()],
  ['another room', ({ w }) => pick(w, 'garden'), ({ w }) => pick(w, 'swap')],
]
it.each(away)('sends a post once, though the box goes and comes back while it is on its way, over %s', async (_, leave, come) => {
  const at = await posting('swap', 'Greens?')
  const { w, fake, send, finish } = at
  await leave(at); await come(at)
  expect(typed(w)).toBe('Greens?')
  expect(send().attributes('disabled')).toBeDefined()
  await w.get('textarea').trigger('keydown', { key: 'Enter', ctrlKey: true }); await flushPromises()
  expect(sentTo(fake, 'post')).toHaveLength(1)
  await w.get('textarea').setValue('Greens, anyone?')
  expect(send().attributes('disabled')).toBeUndefined()
  await w.get('textarea').setValue('Greens?')
  await finish({ ok: true, confirming: true })
  expect(typed(w)).toBe('Greens?')
  expect(w.get('.card-footer [role=status]').text()).toContain('Radio asks you about this')
  expect(send().attributes('disabled')).toBeUndefined()
})
it.each(away)('says why a post was refused while the box was away, over %s', async (_, leave, come) => {
  const at = await posting('swap', 'Greens?')
  const { w, send, finish } = at
  await leave(at)
  await finish({ ok: false, error: 'a moderator muted this computer in that room' })
  expect(w.find('.invalid-feedback').exists()).toBe(false)
  await come(at)
  expect(typed(w)).toBe('Greens?')
  expect(w.get('.invalid-feedback').text()).toBe("A moderator muted this computer in this room, so you can't post here now.")
  expect(send().attributes('disabled')).toBeUndefined()
  await w.get('textarea').setValue('Greens, anyone?')
  expect(w.find('.invalid-feedback').exists()).toBe(false)
})
it('says that a refusal is about what was sent before, once the person writes something else', async () => {
  const { w, finish } = await posting('swap', 'Greens?')
  await pick(w, 'garden'); await pick(w, 'swap')
  await w.get('textarea').setValue('Seeds')
  await finish({ ok: false, error: 'the room is unreachable' })
  const said = 'About what you sent before: Too much waits already for the computer that keeps this room. Try again once it is back.'
  expect(w.get('.invalid-feedback').text()).toBe(said)
  await w.get('textarea').setValue('Seeds?')
  expect(w.get('.invalid-feedback').text()).toBe(said)
  await write(w, 'Seeds?')
  expect(w.find('.invalid-feedback').exists()).toBe(false)
  await finish({ ok: true, confirming: true })
  expect(typed(w)).toBe('Seeds?')
  expect(w.find('.invalid-feedback').exists()).toBe(false)
})
/** Two posts on their way in one room, `first` and then `second`, which is in the box. */
async function two(first: string, second: string) {
  const at = await posting('swap', first)
  await pick(at.w, 'garden'); await pick(at.w, 'swap')
  await write(at.w, second)
  expect(sentTo(at.fake, 'post').map(request => request!.body)).toEqual([first, second])
  return at
}
it('says why the text in the box was refused, though what was sent before is refused after it', async () => {
  const { w, answer } = await two('Greens?', 'Seeds?')
  await answer(1, { ok: false, error: 'that network was left' })
  await answer(0, { ok: false, error: 'the room is unreachable' })
  expect(w.get('.invalid-feedback').text()).toBe('This computer left \u2068makers\u2069, so nothing can be written there.')
  await w.get('textarea').setValue('Seeds')
  expect(w.get('.invalid-feedback').text()).toContain('About what you sent before: Too much waits already')
})
it.each([[{ ok: true, seq: 1 }], [{ ok: true, confirming: true }]])('still says Radio asks about the text in the box, though what was sent before is answered after it with %j', async first => {
  const { w, has, answer } = await two('Greens?', 'Seeds?')
  await answer(1, { ok: true, confirming: true })
  await answer(0, first)
  expect(typed(w)).toBe('Seeds?')
  expect(w.get('.card-footer [role=status]').text()).toContain('Radio asks you about this')
  has.messages.swap = [post(1, 'Seeds?', { participant: { fingerprint: '2'.repeat(16) } })]; await tick()
  expect(typed(w)).toBe('')
})
it('says Radio asks about what the person wrote next, once it does', async () => {
  const { fake, has } = radio()
  const w = await open(fake, 'swap')
  await write(w, 'Greens?')
  await write(w, 'Seeds?')
  expect(w.get('.card-footer [role=status]').text()).toContain('Radio asks you about this')
  has.outbox.swap = [waiting('Seeds?')]; await tick()
  expect(typed(w)).toBe('')
})
it('says Radio asks about an earlier text the person writes again, though the box was empty when it answered', async () => {
  const { w, has, answer } = await two('Greens?', 'Seeds?')
  await answer(1, { ok: true, confirming: true })
  has.outbox.swap = [waiting('Seeds?')]; await tick()
  expect(typed(w)).toBe('')
  await answer(0, { ok: true, confirming: true })
  await w.get('textarea').setValue('Greens?')
  expect(w.get('.card-footer [role=status]').text()).toContain('Radio asks you about this')
})
it('goes by the last time Radio was asked about one text', async () => {
  const { w, has, answer } = await posting('swap', 'Greens?')
  await answer(0, { ok: true, confirming: true })
  vi.setSystemTime((now + 100) * 1000)
  await write(w, 'Greens?')
  await answer(1, { ok: true, confirming: true })
  has.messages.swap = [post(1, 'Greens?', { sent_at: now + 50, participant: { fingerprint: '2'.repeat(16) } })]; await tick()
  expect(typed(w)).toBe('Greens?')
})
it('keeps a room’s refusal and what is on its way out of another room', async () => {
  const { w, fake, send, finish } = await posting('swap', 'Greens?')
  await pick(w, 'queue')
  await w.get('textarea').setValue('Greens?')
  expect(send().attributes('disabled')).toBeUndefined()
  await finish({ ok: false, error: 'that network was left' })
  expect(w.find('.invalid-feedback').exists()).toBe(false)
  await write(w, 'Greens?')
  expect(sentTo(fake, 'post')).toEqual([expect.objectContaining({ room: 'swap', network: makers }), expect.objectContaining({ room: 'queue', network: studio })])
})

/** What this computer goes by in a network, from its key there. */
const ownHome = `m-${'2'.repeat(30)}`
const form = (w: Screen) => w.get('form')
async function newRoom(w: Screen, title: string, where?: string) {
  await w.findAll('button').find(button => button.text() === 'New room')!.trigger('click')
  await form(w).get('input').setValue(title)
  if (where !== undefined) await form(w).get('select').setValue(where)
  await form(w).trigger('submit'); await flushPromises()
}
it('opens a room on this computer unless the person picks a network', async () => {
  const { fake } = radio()
  const w = screen(fake); await flushPromises()
  await newRoom(w, 'Tool shed')
  expect(sentTo(fake, 'create_room')).toEqual([{ room: 'tool-shed', title: 'Tool shed' }])
  expect(w.find('form').exists()).toBe(false)
})
it('offers the networks this computer is in, each with how far it is trusted', async () => {
  const w = screen(radio({}, { network_list: { ok: true, networks: [...networks, network(id('e'), 'old', 'internal', { state: 'left' })] } }).fake); await flushPromises()
  await w.findAll('button').find(button => button.text() === 'New room')!.trigger('click')
  expect(w.findAll('option').map(option => option.text().replace(/[\u2068\u2069]/g, ''))).toEqual(['This computer: only you, here', 'Your computers (personal)', 'studio (internal)', 'makers (external)', 'library (external)'])
  expect((w.get('select').element as HTMLSelectElement).value).toBe('local')
})
it('offers no choice where this computer is in no network', async () => {
  const w = screen(radio({}, { network_list: { ok: true, networks: [] } }).fake); await flushPromises()
  await w.findAll('button').find(button => button.text() === 'New room')!.trigger('click')
  expect(w.find('select').exists()).toBe(false)
})
it('opens a room among the person’s own computers at once', async () => {
  const { fake, has } = radio()
  const w = screen(fake); await flushPromises()
  has.rooms.push(room('trip', home, 'personal'))
  await newRoom(w, 'Trip', home)
  expect(sentTo(fake, 'create_room')).toEqual([{ room: 'trip', title: 'Trip', network: home }])
  expect(w.find('form').exists()).toBe(false)
  expect(w.get('.col-lg-8 .card-title').text()).toBe('trip')
})
it('waits for the person’s yes to a room in another network, then opens it', async () => {
  const { fake, has } = radio()
  const w = screen(fake); await flushPromises()
  await newRoom(w, 'Tools', studio)
  expect(form(w).get('[role=status]').text()).toBe('Radio asks you about this in its own alert, for two minutes once it shows. The room opens here once you say yes there. If you said no, or it ran out, choose Open room again.')
  await tick()
  expect(w.find('form').exists()).toBe(true)
  // A room of the same id in another network is not the one that was asked for.
  has.rooms.push(room('tools', makers, 'external', { title: 'Theirs' })); await tick()
  expect(w.find('form').exists()).toBe(true)
  has.rooms.push(room('tools', studio, 'internal', { title: 'Ours', home: ownHome })); await tick()
  expect(w.find('form').exists()).toBe(false)
  expect(w.get('.col-lg-8 .card-title').text()).toBe('Ours')
})
it('doesn’t take a room another computer opened for the one that was asked for', async () => {
  const { fake, has } = radio()
  const w = screen(fake); await flushPromises()
  await newRoom(w, 'Tools', studio)
  has.rooms.push(room('tools', studio, 'internal', { title: 'Theirs', home: `m-${'1'.repeat(30)}` })); await tick()
  expect(w.find('form').exists()).toBe(true)
  expect(w.get('.col-lg-8 .card-title').text()).toBe('garden')
})
it('stays where the person is when they close the form while Radio is asked which computer this is', async () => {
  let answer = () => {}
  const { fake, has } = radio()
  const w = screen({ ...fake, call: (op, request) => op === 'network_participant_list' ? new Promise<void>(done => { answer = done }).then(() => fake.call(op, request)) : fake.call(op, request) } as Fake); await flushPromises()
  await newRoom(w, 'Tools', studio)
  has.rooms.push(room('tools', studio, 'internal', { home: ownHome })); await tick()
  await form(w).findAll('button').find(button => button.text() === 'Close')!.trigger('click')
  answer(); await flushPromises()
  expect(w.get('.col-lg-8 .card-title').text()).toBe('garden')
})
it('leaves the form open where Radio doesn’t say which computer this is', async () => {
  const { fake, has } = radio({}, { network_participant_list: { ok: false, error: 'busy' } })
  const w = screen(fake); await flushPromises()
  await newRoom(w, 'Tools', studio)
  has.rooms.push(room('tools', studio, 'internal', { home: ownHome }), ...Array.from({ length: 20 }, (_, i) => room(`more-${i}`, studio, 'internal', { last_seq: 1 }))); await tick()
  expect(w.find('form').exists()).toBe(true)
  // Once a poll, however often the list changes in it.
  expect(sentTo(fake, 'network_participant_list')).toHaveLength(1)
})
it('opens the first room of all once the person says yes, and closes its form', async () => {
  const { fake, has } = radio({ rooms: [] })
  const w = screen(fake); await flushPromises()
  await newRoom(w, 'Tools', studio)
  has.rooms.push(room('tools', studio, 'internal', { title: 'Ours', home: ownHome })); await tick()
  expect(w.find('form').exists()).toBe(false)
  expect(w.get('.col-lg-8 .card-title').text()).toBe('Ours')
})
it('leaves the person where they are when an asked room opens after they closed the form', async () => {
  const { fake, has } = radio()
  const w = screen(fake); await flushPromises()
  await newRoom(w, 'Tools', studio)
  await form(w).findAll('button').find(button => button.text() === 'Close')!.trigger('click')
  has.rooms.push(room('tools', studio, 'internal', { home: ownHome })); await tick()
  expect(w.get('.col-lg-8 .card-title').text()).toBe('garden')
})
it('says who gets into a new room, and takes the note back once the form changes', async () => {
  const w = screen(radio().fake); await flushPromises()
  await newRoom(w, 'Tools', studio)
  expect(form(w).get('.form-hint').text()).toBe("Radio asks you first, in its own alert. Only this computer is in the room until others are invited, which this screen can't do yet.")
  await form(w).get('input').setValue('Tools two')
  expect(form(w).find('[role=status]').exists()).toBe(false)
  await form(w).get('select').setValue(home)
  expect(form(w).get('.form-hint').text()).toBe('All of your computers in this network get the room.')
})
it('gives a refused room in plain words', async () => {
  const w = screen(radio({}, { create_room: { ok: false, error: 'the room already exists' } }).fake); await flushPromises()
  await newRoom(w, 'Tools', studio)
  expect(form(w).get('.invalid-feedback').text()).toBe('A room of this id exists already, here or in one of your networks. Choose another id.')
})

/** A new room on its way until `finish`, asked for just before the list of rooms can't be read, until `back`. */
async function creating() {
  let lost = false
  const answers: ((answer: Record<string, unknown>) => void)[] = []
  const { fake, has } = radio({}, { create_room: () => new Promise(resolve => { answers.push(resolve) }) })
  const list = fake.call
  fake.call = (op, request) => op === 'list_rooms' && lost ? Promise.resolve({ ok: false, error: 'busy' }) : list.call(fake, op, request)
  const w = screen(fake); await flushPromises()
  await newRoom(w, 'Tools', studio)
  lost = true; await tick()
  expect(w.find('form').exists()).toBe(false)
  return { w, fake, has, finish: async (answer: Record<string, unknown>) => { answers.shift()!(answer); await flushPromises() }, back: async () => { lost = false; await tick() } }
}
const filled = (w: Screen) => [...form(w).findAll('input').map(input => input.element.value), form(w).get('select').element.value]
const openRoom = (w: Screen) => form(w).findAll('button').find(button => button.text() === 'Open room')!
it('says Radio asks about a room it answered while the list couldn’t be read, and opens it after the yes', async () => {
  const { w, has, finish, back } = await creating()
  await finish({ ok: true, confirming: true }); await back()
  expect(filled(w)).toEqual(['Tools', 'tools', studio])
  expect(form(w).get('[role=status]').text()).toContain('Radio asks you about this')
  has.rooms.push(room('tools', studio, 'internal', { title: 'Ours', home: ownHome })); await tick()
  expect(w.find('form').exists()).toBe(false)
  expect(w.get('.col-lg-8 .card-title').text()).toBe('Ours')
})
it('says why a room was refused while the list couldn’t be read', async () => {
  const { w, finish, back } = await creating()
  await finish({ ok: false, error: 'the room already exists' }); await back()
  expect(filled(w)).toEqual(['Tools', 'tools', studio])
  expect(form(w).get('.invalid-feedback').text()).toBe('A room of this id exists already, here or in one of your networks. Choose another id.')
})
it('takes the focus when the person opens the form, and not when it comes back after a failed read', async () => {
  let lost = false
  const { fake } = radio()
  const list = fake.call
  fake.call = (op, request) => op === 'list_rooms' && lost ? Promise.resolve({ ok: false, error: 'busy' }) : list.call(fake, op, request)
  const w = mount(RadioScreen, { attachTo: document.body, props: { words }, global: { provide: { [radioTransport.key as symbol]: fake } } })
  mounted.push(w); await flushPromises()
  const start = () => w.findAll('button').find(button => button.text() === 'New room')!.trigger('click')
  await start()
  const title = () => form(w).get('input').element
  expect(document.activeElement).toBe(title())
  await form(w).get('input').setValue('Tools')
  await start()
  // Even where the title had it: the person may have gone elsewhere in the app meanwhile.
  lost = true; await tick(); lost = false; await tick()
  expect(title().value).toBe('Tools')
  expect(document.activeElement).not.toBe(title())
})
it('keeps the focus in the title as the first room comes and the last one goes', async () => {
  const { fake, has } = radio({ rooms: [] })
  const w = mount(RadioScreen, { attachTo: document.body, props: { words }, global: { provide: { [radioTransport.key as symbol]: fake } } })
  mounted.push(w); await flushPromises()
  await w.findAll('button').find(button => button.text() === 'New room')!.trigger('click')
  await form(w).get('input').setValue('Too')
  for (const now of [rooms(), []]) {
    const before = form(w).element
    has.rooms = now; await tick()
    expect(form(w).element).not.toBe(before)
    expect(form(w).get('input').element.value).toBe('Too')
    expect(document.activeElement).toBe(form(w).get('input').element)
  }
  form(w).get('input').element.blur()
  has.rooms = rooms(); await tick()
  expect(document.activeElement).toBe(document.body)
})
it('asks for a room once, though the form goes and comes back while it is on its way', async () => {
  const { w, fake, finish, back } = await creating()
  await back()
  expect(filled(w)).toEqual(['Tools', 'tools', studio])
  expect(openRoom(w).attributes('disabled')).toBeDefined()
  await form(w).trigger('submit'); await flushPromises()
  expect(sentTo(fake, 'create_room')).toHaveLength(1)
  await finish({ ok: true, confirming: true })
  expect(form(w).get('[role=status]').text()).toContain('Radio asks you about this')
  expect(openRoom(w).attributes('disabled')).toBeUndefined()
})
it('puts no late answer about a room that opened meanwhile into the next form', async () => {
  let second!: (answer: Record<string, unknown>) => void
  let count = 0
  const { fake, has } = radio({}, { create_room: () => ++count === 1 ? { ok: true, confirming: true } : new Promise(resolve => { second = resolve }) })
  const w = screen(fake); await flushPromises()
  await newRoom(w, 'Tools', studio)
  await form(w).trigger('submit'); await flushPromises()
  has.rooms.push(room('tools', studio, 'internal', { title: 'Ours', home: ownHome })); await tick()
  expect(w.find('form').exists()).toBe(false)
  await w.findAll('button').find(button => button.text() === 'New room')!.trigger('click')
  expect(filled(w)).toEqual(['', '', 'local'])
  await form(w).get('input').setValue('Shed')
  expect(openRoom(w).attributes('disabled')).toBeUndefined()
  second({ ok: false, error: 'the room already exists' }); await flushPromises()
  expect(form(w).find('.invalid-feedback').exists()).toBe(false)
  expect(filled(w)).toEqual(['Shed', 'shed', 'local'])
})

const council = { rooms: [room('garden', 'local', 'local'), room('council', makers, 'external')] }
const panel = { deliberation_state: (request: Record<string, unknown> | undefined) => request?.room === 'council' ? { ...fixture('47-deliberation_state'), room_network: makers } : fixture('52-deliberation_state_plain_room'),
  deliberation_result: { ok: false, error: 'no round has finished yet' } }
it('interjects in a network’s deliberation the same way', async () => {
  const { fake, has } = radio(council, panel)
  const w = await open(fake, 'council')
  expect(hint(w)).toBe("The panel keeps going. Your words reach each seat on its next turn. You post as “sam” from “Jordan”, this computer's name in makers. Radio asks you first, in its own alert. People there see that, and this network's own key, never your other networks.")
  await write(w, 'Mind the budget')
  expect(sentTo(fake, 'post')).toEqual([{ room: 'council', author: human, body: 'Mind the budget', networks: true, network: makers }])
  expect(typed(w)).toBe('Mind the budget')
  expect(w.get('.card-footer [role=status]').text()).toContain('Radio asks you about this')
  has.outbox.council = [waiting('Mind the budget')]; await tick()
  expect(typed(w)).toBe('')
  expect(w.find('.card-footer [role=status]').exists()).toBe(false)
  expect(w.get('.col-lg-8 .chat-bubble').text()).toContain('Sent, not delivered yet')
})
it('keeps an interjection through a failed read and past the end, until it arrives', async () => {
  let answer = 'open'
  const { fake, has } = radio(council, { ...panel, deliberation_state: request => {
    if (request?.room !== 'council') return fixture('52-deliberation_state_plain_room')
    const open = panel.deliberation_state(request) as { deliberation: object }
    return answer === 'busy' ? { ok: false, error: 'busy' } : { ...open, deliberation: { ...open.deliberation, outcome: answer } }
  } })
  const w = await open(fake, 'council')
  await write(w, 'Mind the budget')
  answer = 'busy'; await tick()
  expect(w.find('textarea').exists()).toBe(false)
  answer = 'deadlock'; await tick()
  expect(typed(w)).toBe('Mind the budget')
  expect(hint(w)).toBe('The panel is over, so no seat reads this any more. Copy your words if you want to keep them, or clear them.')
  expect(w.get('.card-footer [role=status]').text()).toBe('Radio asks you about this in its own alert, for two minutes once it shows. Choosing Post there still puts your words in the room.')
  expect(w.findAll('button').some(button => button.text() === 'Interject')).toBe(false)
  await w.get('textarea').trigger('keydown', { key: 'Enter', ctrlKey: true }); await flushPromises()
  expect(sentTo(fake, 'post')).toHaveLength(1)
  has.messages.council = [post(1, 'Mind the budget', { author: { kind: 'person', name: 'person' }, participant: { fingerprint: '2'.repeat(16) } })]; await tick()
  expect(w.find('textarea').exists()).toBe(false)
})
/** An interjection on its way until `finish`, in a deliberation whose state can't be read from then on, until `back`. */
async function interjecting() {
  let lost = false
  let finish!: (answer: Record<string, unknown>) => void
  const { fake, has } = radio(council, { ...panel, deliberation_state: request => lost && request?.room === 'council' ? { ok: false, error: 'busy' } : panel.deliberation_state(request),
    post: () => new Promise(resolve => { finish = resolve }) })
  const w = await open(fake, 'council')
  await write(w, 'Mind the budget')
  lost = true; await tick()
  expect(w.find('textarea').exists()).toBe(false)
  return { w, fake, has, finish: async (answer: Record<string, unknown>) => { finish(answer); await flushPromises() }, back: async () => { lost = false; await tick() } }
}
it('empties the box when an interjection is taken while the deliberation can’t be read', async () => {
  const { w, finish, back } = await interjecting()
  await finish({ ok: true, seq: 1 }); await back()
  expect(typed(w)).toBe('')
  expect(w.find('.card-footer [role=status]').exists()).toBe(false)
})
it('says Radio asks about an interjection it answered while the deliberation couldn’t be read', async () => {
  const { w, has, finish, back } = await interjecting()
  await finish({ ok: true, confirming: true }); await back()
  expect(typed(w)).toBe('Mind the budget')
  expect(w.get('.card-footer [role=status]').text()).toContain('Radio asks you about this')
  has.outbox.council = [waiting('Mind the budget')]; await tick()
  expect(typed(w)).toBe('')
})
it('says why an interjection was refused while the deliberation couldn’t be read', async () => {
  const { w, finish, back } = await interjecting()
  await finish({ ok: false, error: 'a moderator muted this computer in that room' }); await back()
  expect(typed(w)).toBe('Mind the budget')
  expect(w.get('.invalid-feedback').text()).toBe("A moderator muted this computer in this room, so you can't post here now.")
})
it('sends an interjection once, though the box goes and comes back while it is on its way', async () => {
  const { w, fake, finish, back } = await interjecting()
  await back()
  expect(typed(w)).toBe('Mind the budget')
  expect(w.get('textarea').attributes('readonly')).toBeDefined()
  expect(w.findAll('button').find(button => button.text() === 'Interject')!.attributes('disabled')).toBeDefined()
  await w.get('textarea').trigger('keydown', { key: 'Enter', ctrlKey: true }); await flushPromises()
  expect(sentTo(fake, 'post')).toHaveLength(1)
  await finish({ ok: true, seq: 1 })
  expect(typed(w)).toBe('')
  expect(w.get('textarea').attributes('readonly')).toBeUndefined()
})
it('keeps what the person wrote since, when an asked interjection arrives, and forgets what was asked', async () => {
  const { fake, has } = radio(council, panel)
  const w = await open(fake, 'council')
  await write(w, 'Mind the budget')
  await w.get('textarea').setValue('And the frost')
  has.messages.council = [post(1, 'Mind the budget', { participant: { fingerprint: '2'.repeat(16) } })]; await tick()
  expect(typed(w)).toBe('And the frost')
  await w.get('textarea').setValue('Mind the budget')
  expect(w.find('.card-footer [role=status]').exists()).toBe(false)
})
it('offers no way to interject in a network that was left', async () => {
  const w = await open(radio(council, { ...panel, network_list: { ok: true, networks: [network(makers, 'makers', 'external', { state: 'left' })] } }).fake, 'council')
  expect(w.find('textarea').exists()).toBe(false)
  expect(w.get('.col-lg-8 .card-footer').text()).toBe('This computer left \u2068makers\u2069, so its rooms are read only here.')
})
