import { flushPromises, mount } from '@vue/test-utils'
import { afterEach, beforeEach, expect, it, vi } from 'vitest'
import RadioScreen from '../src/RadioScreen.vue'
import { radioTransport } from '../src/transport'
import { fixture, fixtureTransport } from './fake-transport'

const words = { deliberations: 'Panels', deliberation: 'Panel', thisComputer: 'this computer', person: 'sam' }
const id = (letter: string) => letter.repeat(64)
const [home, studio, makers, library] = ['a', 'b', 'c', 'd'].map(id) as [string, string, string, string]
const network = (at: string, name: string, scope: string, extra = {}) => ({ id: at, name, scope, state: 'member', work_together: false, ...extra })
const networks = [network(home, 'home', 'personal'), network(studio, 'studio', 'internal'), network(makers, 'makers', 'external'), network(library, 'library', 'external')]
const room = (name: string, title: string, at: string, scope: string) => ({ id: name, home: 'test-host', title, created: 1700000000, last_seq: 0, network: at, scope })
const rooms = [room('garden', 'Garden', 'local', 'local'), room('draft', 'Grant draft', studio, 'internal'), room('swap', 'Seed swap', makers, 'external'), room('council', 'Council', makers, 'external')]
const now = 1_800_000_000
const juniper = { kind: 'helper', name: 'juniper' }
const human = { kind: 'human', name: 'sam' }
const hex = (n: number) => String(n).padStart(32, '0')
const write = (n: number, extra = {}) => ({ id: hex(n), room: 'swap', network: makers, kind: 'post', author: juniper, body: 'Which crops do well in part shade?', drafted_from: studio, leak_check: 'passed', held_at: now, ...extra })

const mounted: ReturnType<typeof mount>[] = []
beforeEach(() => { localStorage.clear(); vi.useFakeTimers(); vi.setSystemTime(now * 1000) })
afterEach(() => { mounted.splice(0).forEach(w => w.unmount()); vi.useRealTimers() })

function radio(held: Record<string, unknown>[], overrides: Parameters<typeof fixtureTransport>[0] = {}, listed = rooms) {
  const has = { held }
  const labels = (request: Record<string, unknown> | undefined) => {
    const at = listed.find(item => item.id === request?.room)
    return request?.networks ? { room_network: at?.network, room_scope: at?.scope } : {}
  }
  const plain = fixture('52-deliberation_state_plain_room')
  return { has, fake: fixtureTransport({
    network_list: { ok: true, shared: false, networks },
    list_rooms: request => ({ ok: true, rooms: request?.networks ? listed : listed.filter(item => item.network === 'local').map(({ network, scope, ...item }) => item) }),
    read: request => ({ ok: true, messages: [], ...labels(request) }),
    status: request => ({ ok: true, status: [], ...labels(request) }),
    deliberation_state: request => request?.room === 'council' ? { ok: true, ...labels(request), deliberation: { kind: 'text', round: 0, seats: [juniper], posted: [], outcome: 'open', expired: false } } : plain,
    network_participant_list: { ok: true, network_participants: [{ computer: id('2'), own: true, participant: { fingerprint: '2'.repeat(16), name: 'Jordan' } }] },
    outbox_list: () => ({ ok: true, held_posts: has.held }),
    outbox_approve: { ok: true, confirming: true },
    outbox_decline: { ok: true, confirming: true },
    ...overrides,
  }) }
}
type Fake = ReturnType<typeof radio>['fake']
async function screen(fake: Fake, props: Record<string, unknown> = {}) {
  const w = mount(RadioScreen, { attachTo: document.body, props: { words, ...props }, global: { provide: { [radioTransport.key as symbol]: fake } } })
  mounted.push(w)
  await flushPromises()
  return w
}
type Screen = Awaited<ReturnType<typeof screen>>
const flat = (text: string) => text.replace(/\s+/g, ' ')
const waiting = (w: Screen) => w.find('[data-held]')
const review = (w: Screen) => w.get('[data-review]')
const button = (w: { findAll: Screen['findAll'] }, text: string) => w.findAll('button').find(item => item.text() === text)!
async function open(w: Screen, index = 0) { await waiting(w).findAll('button')[index]!.trigger('click'); await flushPromises() }
async function press(w: Screen, text: string) { await button(review(w), text).trigger('click'); await flushPromises() }
async function edit(w: Screen, text: string) { await review(w).get('textarea').setValue(text) }
async function tick() { await vi.advanceTimersByTimeAsync(5000); await flushPromises() }
const sentTo = (fake: Fake, op: string) => fake.calls.filter(call => call.op === op).map(call => call.request)

it('shows nothing where nothing waits', async () => {
  const w = await screen(radio([]).fake)
  expect(waiting(w).exists()).toBe(false)
  expect(w.find('.alert').exists()).toBe(false)
})
it('lists what waits: where it goes, who drafted it and what the leak check said', async () => {
  const { fake } = radio([write(1), write(2, { leak_check: 'flagged', kind: 'turn', room: 'council' }), write(3, { leak_check: 'not_run', kind: 'room', room: 'greens', body: 'Greens for shade' }), write(4, { kind: 'convene', room: 'beds', body: 'Which bed first?' })])
  const w = await screen(fake)
  expect(sentTo(fake, 'outbox_list')[0]).toBeUndefined()
  expect(waiting(w).get('.card-header').text()).toContain('4')
  const items = waiting(w).findAll('button').map(item => flat(item.text()))
  expect(items[0]).toContain('Seed swap')
  expect(items[0]).toContain('Post · drafted by juniper · helper')
  expect(items[0]).toContain('External makers')
  expect(items[0]).toContain('leak check passed')
  expect(items[1]).toContain('Council')
  expect(items[1]).toContain('Turn')
  expect(items[1]).toContain('leak check found something')
  expect(items[2]).toContain('Greens for shade')
  expect(items[2]).toContain('New room')
  expect(items[2]).toContain('no leak check')
  expect(items[3]).toContain('Which bed first?')
  expect(items[3]).toContain('New panel')
})
it('shows it where there is no room at all', async () => {
  const w = await screen(radio([write(1, { kind: 'room', room: 'greens', body: 'Greens' })], {}, []).fake)
  expect(waiting(w).text()).toContain('Greens')
  await open(w)
  expect((review(w).get('textarea').element as HTMLTextAreaElement).value).toBe('Greens')
})
it('shows the oldest five first, and the rest when asked', async () => {
  const w = await screen(radio(Array.from({ length: 7 }, (_, n) => write(n + 1, { body: `Draft ${n}` }))).fake)
  expect(waiting(w).findAll('.list-group-item')).toHaveLength(5)
  await button(waiting(w), 'Show all 7').trigger('click')
  expect(waiting(w).findAll('.list-group-item')).toHaveLength(7)
  expect(button(waiting(w), 'Show all 7')).toBeUndefined()
})
it('shows the exact text, where it is from and goes, and who posts it, over the room it goes to', async () => {
  const body = 'We are planning a garden.\n\n  Which crops did well?'
  const w = await screen(radio([write(1, { body })]).fake)
  await open(w)
  const text = flat(review(w).text())
  expect(text).toContain('Review before it goes to makers')
  expect(text).toMatch(/Internal ?From studio/)
  expect(text).toContain('Drafted by juniper · helper')
  expect(text).toContain('You post as “sam” from “Jordan”, this computer\'s name in makers. Radio asks you first, in its own alert.')
  expect((review(w).get('textarea').element as HTMLTextAreaElement).value).toBe(body)
  expect(w.findAll('.col-lg-8 .card-title').map(item => item.text())).toContain('Seed swap')
  expect(w.element.ownerDocument.activeElement).toBe(review(w).element)
})
it('says so when the app didn’t say where it was drafted, and names this computer', async () => {
  const { drafted_from: _, ...unsaid } = write(1)
  const w = await screen(radio([unsaid, write(2, { drafted_from: 'local' })]).fake)
  await open(w)
  expect(flat(review(w).text())).toContain('The app didn\'t say which of your networks')
  await open(w, 1)
  expect(flat(review(w).text())).toContain('From This computer')
})
it('approves as the person only once Radio’s own alert has a yes, and says so', async () => {
  const { fake, has } = radio([write(1)])
  const w = await screen(fake)
  await open(w)
  await press(w, 'Approve and post')
  expect(sentTo(fake, 'outbox_approve')).toEqual([{ id: hex(1), as: human }])
  expect(flat(review(w).get('[role=status]').text())).toContain('Radio asks you about this in its own alert, for two minutes once it shows. Nothing goes until you choose Approve there.')
  await tick()
  expect(waiting(w).exists()).toBe(true)
  has.held = []
  await tick()
  expect(waiting(w).exists()).toBe(false)
  expect(w.find('[data-review]').exists()).toBe(false)
  expect(w.get('.col-lg-8 [role=status]').text()).toBe('That no longer waits for your review: it was sent, or declined.')
  await w.findAll('.list-group-item').find(item => item.text().includes('Garden'))!.trigger('click')
  await flushPromises()
  expect(w.find('.col-lg-8 [role=status]').exists()).toBe(false)
})
it('declines it with the same care', async () => {
  const { fake } = radio([write(1)])
  const w = await screen(fake)
  await open(w)
  await press(w, 'Decline')
  expect(sentTo(fake, 'outbox_decline')).toEqual([{ id: hex(1) }])
  expect(sentTo(fake, 'outbox_approve')).toEqual([])
  expect(flat(review(w).get('[role=status]').text())).toContain('It keeps waiting here until you choose Decline there.')
})
it('lets nobody edit the text where the app has no leak check', async () => {
  const w = await screen(radio([write(1)]).fake)
  await open(w)
  expect(review(w).get('textarea').attributes('readonly')).toBeDefined()
  expect(review(w).text()).not.toContain('Edit it as you like')
})
it('runs the app’s leak check on an edited text, and sends both', async () => {
  const { fake } = radio([write(1)])
  const onLeakCheck = vi.fn(async () => 'passed')
  const w = await screen(fake, { onLeakCheck })
  await open(w)
  expect(review(w).text()).toContain('Edit it as you like')
  await press(w, 'Approve and post')
  expect(onLeakCheck).not.toHaveBeenCalled()
  await edit(w, 'Which crops like shade?')
  expect(review(w).find('[role=status]').exists()).toBe(false)
  await press(w, 'Approve and post')
  expect(onLeakCheck.mock.calls).toEqual([['Which crops like shade?', { id: 'swap', network: makers }]])
  expect(sentTo(fake, 'outbox_approve')).toEqual([{ id: hex(1), as: human }, { id: hex(1), as: human, body: 'Which crops like shade?', leak_check: 'passed' }])
})
it('keeps an edited text the check flags until the person approves that very text again', async () => {
  const { fake } = radio([write(1)])
  const onLeakCheck = vi.fn(async () => 'flagged')
  const w = await screen(fake, { onLeakCheck })
  await open(w)
  await edit(w, 'Our budget is 40')
  await press(w, 'Approve and post')
  expect(sentTo(fake, 'outbox_approve')).toEqual([])
  expect(review(w).get('.alert-danger').text()).toContain('Leak check: it found something in your text')
  await edit(w, 'Our budget is 41')
  expect(review(w).find('.alert-danger').exists()).toBe(false)
  await press(w, 'Approve and post')
  expect(onLeakCheck).toHaveBeenCalledTimes(2)
  expect(sentTo(fake, 'outbox_approve')).toEqual([])
  await press(w, 'Approve it anyway')
  expect(onLeakCheck).toHaveBeenCalledTimes(2)
  expect(sentTo(fake, 'outbox_approve')).toEqual([{ id: hex(1), as: human, body: 'Our budget is 41', leak_check: 'flagged' }])
})
it('sends nothing when the leak check fails or answers something else', async () => {
  for (const onLeakCheck of [async () => { throw new Error('no') }, async () => 'fine', () => undefined]) {
    const { fake } = radio([write(1)])
    const w = await screen(fake, { onLeakCheck })
    await open(w)
    await edit(w, 'Edited')
    await press(w, 'Approve and post')
    expect(sentTo(fake, 'outbox_approve')).toEqual([])
    expect(review(w).text()).toContain("The leak check couldn't be run, so nothing was asked or sent.")
  }
})
it('keeps an edit while the person looks at something else, and takes none that is empty or too long', async () => {
  const { fake } = radio([write(1), write(2, { kind: 'status', key: 'mood', body: 'Ready' }), write(3, { kind: 'room', room: 'greens', body: 'Greens' })])
  const w = await screen(fake, { onLeakCheck: async () => 'passed' })
  await open(w)
  await edit(w, 'Mine')
  await open(w, 1)
  expect((review(w).get('textarea').element as HTMLTextAreaElement).value).toBe('Ready')
  await edit(w, 'x'.repeat(200))
  expect(button(review(w), 'Approve and post').attributes('disabled')).toBeUndefined()
  await edit(w, 'x'.repeat(201))
  expect(button(review(w), 'Approve and post').attributes('disabled')).toBeDefined()
  expect(review(w).text()).toContain('at most 200 characters')
  await open(w, 2)
  await edit(w, 'x'.repeat(121))
  expect(review(w).text()).toContain('at most 120 characters')
  await open(w)
  expect((review(w).get('textarea').element as HTMLTextAreaElement).value).toBe('Mine')
  await edit(w, ' ')
  expect(button(review(w), 'Approve and post').attributes('disabled')).toBeDefined()
  await edit(w, 'é'.repeat(2049))
  expect(review(w).text()).toContain('at most 4 KB')
})
it('offers the app’s members of that network as who posts it, and no other', async () => {
  const { fake } = radio([write(1), write(2, { shared_with: library })])
  const members = [{ kind: 'helper', name: 'fern', network: makers }, { kind: 'helper', name: 'moss', network: library }, { kind: 'helper', name: 'ivy', network: studio }]
  const w = await screen(fake, { members })
  await open(w)
  expect(review(w).findAll('.form-selectgroup-label').map(item => flat(item.text()))).toEqual(['You', 'fern · helper'])
  await review(w).findAll('input[type=radio]')[1]!.setValue()
  expect(flat(review(w).text())).not.toContain('You post as')
  await press(w, 'Approve and post')
  expect(sentTo(fake, 'outbox_approve')).toEqual([{ id: hex(1), as: { kind: 'helper', name: 'fern' } }])
  await open(w, 1)
  expect(review(w).findAll('.form-selectgroup-label')).toHaveLength(3)
  expect((review(w).findAll('input[type=radio]')[0]!.element as HTMLInputElement).checked).toBe(true)
})
it('sends a turn as its seat, and has this computer open a room or a deliberation', async () => {
  const convene = { kind: 'list', n: 3, seats: [juniper, { kind: 'helper', name: 'fern' }], time_box: '10m' }
  const { fake } = radio([write(1, { kind: 'turn', room: 'council' }), write(2, { kind: 'convene', room: 'beds', body: 'Which bed first?', convene })])
  const w = await screen(fake, { members: [{ kind: 'helper', name: 'fern', network: makers }] })
  await open(w)
  expect(review(w).find('input[type=radio]').exists()).toBe(false)
  expect(flat(review(w).text())).toContain('It goes as the turn of juniper · helper')
  await press(w, 'Approve and post')
  await open(w, 1)
  const text = flat(review(w).text())
  for (const part of ['This computer opens it', 'juniper · helper, fern · helper', 'A list of 3', '10m']) expect(text).toContain(part)
  await press(w, 'Approve and open')
  expect(sentTo(fake, 'outbox_approve')).toEqual([{ id: hex(1) }, { id: hex(2) }])
})
it('shows a status line’s key and that it has run out', async () => {
  const w = await screen(radio([write(1, { kind: 'status', key: 'mood', body: 'Ready', expires_at: now - 1 }), write(2, { kind: 'status', key: 'mood', body: 'Ready', expires_at: now + 90000 })]).fake)
  await open(w)
  expect(review(w).text()).toContain('mood')
  expect(review(w).text()).toContain('This status line has run out, so Radio won\'t send it.')
  expect(button(review(w), 'Approve and post').attributes('disabled')).toBeDefined()
  expect(button(review(w), 'Decline').attributes('disabled')).toBeUndefined()
  await open(w, 1)
  expect(review(w).text()).not.toContain('has run out')
  expect(button(review(w), 'Approve and post').attributes('disabled')).toBeUndefined()
})
it('says what the leak check said of the draft, and warns where none ran', async () => {
  const w = await screen(radio([write(1), write(2, { leak_check: 'flagged' }), write(3, { leak_check: 'not_run' }), write(4, { leak_check: 'odd' })]).fake)
  await open(w)
  expect(review(w).find('.alert').exists()).toBe(false)
  expect(review(w).text()).toContain('The app\'s leak check found nothing in it.')
  await open(w, 1)
  expect(review(w).get('.alert-danger').text()).toContain('Leak check: it found something')
  for (const index of [2, 3]) {
    await open(w, index)
    expect(review(w).get('.alert-warning').text()).toContain('No leak check ran on this')
  }
})
it('reads a refusal as a plain sentence, and keeps the text', async () => {
  let answer: Record<string, unknown> | 'unreachable' = { ok: false, error: 'that held post already waits for confirmation' }
  const { fake } = radio([write(1)], { outbox_approve: () => answer, outbox_decline: () => answer })
  const w = await screen(fake)
  await open(w)
  await press(w, 'Approve and post')
  expect(review(w).text()).toContain('Radio is asking you about this already. Answer its own alert.')
  answer = { ok: false, error: "this computer cannot show Radio's confirmation" }
  await press(w, 'Decline')
  expect(review(w).text()).toContain("Radio can't ask you on this computer, so this can be neither sent nor declined from here.")
  answer = 'unreachable'
  await press(w, 'Approve and post')
  expect(review(w).text()).toContain("Radio isn't reachable, so nothing was asked or sent.")
  answer = { ok: true, seq: 'odd' }
  await press(w, 'Approve and post')
  expect(review(w).text()).toContain("Radio's answer couldn't be read; see whether this still waits before trying again.")
  expect(review(w).find('[role=status]').exists()).toBe(false)
})
it('says when what waits can’t be read, and keeps what it had', async () => {
  let answer: Record<string, unknown> = { ok: true, held_posts: [write(1)] }
  const { fake } = radio([], { outbox_list: () => answer })
  const w = await screen(fake)
  answer = { ok: false, error: 'not allowed' }
  await tick()
  expect(waiting(w).text()).toContain('Seed swap')
  expect(w.get('.alert-danger').text()).toBe('What waits for your review can\'t be read now: not allowed')
  answer = { ok: true, held_posts: [write(1, { author: 'juniper' })] }
  await tick()
  expect(w.get('.alert-danger').text()).toContain('an answer this screen cannot read')
  answer = { ok: true, held_posts: [] }
  await tick()
  expect(w.find('.alert-danger').exists()).toBe(false)
})

const pick = async (w: Screen, name: string) => { await w.findAll('.list-group-item').find(item => item.text().includes(name))!.trigger('click'); await flushPromises() }
it('hands the open room to the app to ask an external network, from a trusted room alone', async () => {
  const onAskOutside = vi.fn()
  const w = await screen(radio([]).fake, { onAskOutside })
  await pick(w, 'Grant draft')
  await button(w, 'Ask an external network…').trigger('click')
  expect(onAskOutside.mock.calls).toEqual([[{ id: 'draft', network: studio }]])
  await pick(w, 'Seed swap')
  expect(button(w, 'Ask an external network…')).toBeUndefined()
  const without = await screen(radio([]).fake)
  await pick(without, 'Grant draft')
  expect(without.text()).not.toContain('Outside conversations')
  const alone = await screen(radio([], { network_list: { ok: true, shared: false, networks: networks.slice(0, 2) } }).fake, { onAskOutside })
  await pick(alone, 'Grant draft')
  expect(button(alone, 'Ask an external network…')).toBeUndefined()
})
it('lists the outside conversations the app says a room has, with what waits for each', async () => {
  const from = { id: 'draft', network: studio }
  const outside = [{ from, to: { id: 'swap', network: makers } }, { from, to: { id: 'beds', network: makers } }, { from: { id: 'draft', network: library }, to: { id: 'council', network: makers } }]
  const { fake } = radio([write(1), write(2), write(3, { kind: 'convene', room: 'beds', body: 'Which bed first?' })])
  const w = await screen(fake, { outside })
  await pick(w, 'Grant draft')
  const list = w.get('[data-outside]')
  const items = list.findAll('.list-group-item').map(item => flat(item.text()))
  expect(items).toHaveLength(2)
  expect(items[0]).toContain('Seed swap')
  expect(items[0]).toContain('2 waiting for your review')
  expect(items[1]).toContain('Which bed first?')
  expect(items[1]).toContain('1 waiting for your review')
  expect(list.findAll('.list-group-item')[1]!.text()).not.toContain('Open')
  await list.findAll('button').find(item => item.text() === 'Review')!.trigger('click')
  await flushPromises()
  expect(flat(review(w).text())).toContain('Review before it goes to makers')
  await pick(w, 'Grant draft')
  await w.get('[data-outside]').findAll('button').find(item => item.text() === 'Open')!.trigger('click')
  await flushPromises()
  expect(w.get('.col-lg-8 .card-title').text()).toBe('Seed swap')
})

it('asks again only once the last answer has come', async () => {
  let release = (): void => {}
  const slow = new Promise<void>(resolve => { release = resolve })
  const { fake } = radio([], { outbox_list: async () => { await slow; return { ok: true, held_posts: [write(1)] } } })
  const w = await screen(fake)
  await tick(); await tick()
  expect(sentTo(fake, 'outbox_list')).toHaveLength(1)
  release()
  await flushPromises()
  expect(waiting(w).text()).toContain('Seed swap')
  await tick()
  expect(sentTo(fake, 'outbox_list')).toHaveLength(2)
})
it('goes back to the person when the app’s members change, so no other one posts it', async () => {
  const { fake } = radio([write(1)])
  const bound = (name: string) => ({ kind: 'helper', name, network: makers })
  const w = await screen(fake, { members: [bound('fern')] })
  await open(w)
  await review(w).findAll('input[type=radio]')[1]!.setValue()
  await w.setProps({ members: [bound('moss')] })
  await press(w, 'Approve and post')
  expect(sentTo(fake, 'outbox_approve')).toEqual([{ id: hex(1), as: human }])
})
it('leaves the open room as it is for a write into a deliberation, and still says who posts there', async () => {
  const w = await screen(radio([write(1, { room: 'council' })]).fake)
  await pick(w, 'Garden')
  await open(w)
  expect(w.findAll('.col-lg-8 .card-title').map(item => item.text())).toContain('Garden')
  expect(flat(review(w).text())).toContain('from “Jordan”')
})
it('offers no outside where the person is in no external network now, or the room is shared with a less trusted one', async () => {
  const left = networks.map(item => item.scope === 'external' ? { ...item, state: 'left' } : item)
  const w = await screen(radio([], { network_list: { ok: true, shared: false, networks: left } }).fake, { onAskOutside: () => {} })
  await pick(w, 'Grant draft')
  expect(w.find('[data-outside]').exists()).toBe(false)
  const joint = await screen(radio([], {}, rooms.map(item => item.id === 'draft' ? { ...item, shared_with: makers } : item)).fake, { onAskOutside: () => {} })
  await pick(joint, 'Grant draft')
  expect(joint.find('[data-outside]').exists()).toBe(false)
})
it('counts what waits by network, since two networks can have a room of one id', async () => {
  const w = await screen(radio([write(1, { network: library })]).fake, { outside: [{ from: { id: 'draft', network: studio }, to: { id: 'swap', network: makers } }] })
  await pick(w, 'Grant draft')
  expect(w.get('[data-outside]').text()).toContain('Seed swap')
  expect(w.get('[data-outside]').text()).not.toContain('waiting for your review')
})
