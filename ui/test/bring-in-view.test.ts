import { flushPromises, mount } from '@vue/test-utils'
import { afterEach, beforeEach, expect, it, vi } from 'vitest'
import RadioScreen from '../src/RadioScreen.vue'
import { radioTransport } from '../src/transport'
import { fixture, fixtureTransport } from './fake-transport'

const words = { deliberations: 'Panels', deliberation: 'Panel', thisComputer: 'this computer', person: 'sam' }
const id = (letter: string) => letter.repeat(64)
const [home, studio, makers] = ['a', 'b', 'c'].map(id) as [string, string, string]
const network = (at: string, name: string, scope: string, extra = {}) => ({ id: at, name, scope, state: 'member', work_together: false, ...extra })
const networks = [network(home, 'home', 'personal'), network(studio, 'studio', 'internal'), network(makers, 'makers', 'external')]
const room = (name: string, at: string, scope: string, extra = {}) => ({ id: name, home: 'test-host', title: name, created: 1700000000, last_seq: 0, network: at, scope, ...extra })
const now = 1_800_000_000
const human = { kind: 'human', name: 'sam' }
const mara = { author: { kind: 'person', name: 'mara' }, participant: { fingerprint: '1'.repeat(16), name: 'Mara' } }
const post = (seq: number, body: string, extra = {}) => ({ seq, kind: 'post', author_host: 'test-host', body, sent_at: now, delivered_at: null, ...mara, ...extra })
const swapped = () => [post(1, 'Any shade-tolerant greens?'), post(2, 'mood', { kind: 'status_set' }), post(3, 'Not this one'), post(4, 'Sorrel comes back.'), post(5, 'Hidden words', { hidden: true })]
const mounted: ReturnType<typeof mount>[] = []
beforeEach(() => { localStorage.clear(); vi.useFakeTimers(); vi.setSystemTime(now * 1000) })
afterEach(() => { mounted.splice(0).forEach(w => w.unmount()); document.body.innerHTML = ''; vi.useRealTimers() })

const agreed = { ...fixture('50-deliberation_result'), result: { outcome: 'agreed', answer: ['Sorrel', 'Chard'], groups: [{ members: ['fern', 'moss'], weight: 2, answer: ['Sorrel', 'Chard'] }], dissent: [{ member: 'ivy', holdout: true, objections: '' }, { member: 'fern', holdout: false, objections: 'none' }], trajectory: { rounds: 2 } }, markdown: '' }
function radio(overrides: Parameters<typeof fixtureTransport>[0] = {}) {
  const has = { messages: swapped() as Record<string, unknown>[], rooms: [room('garden', 'local', 'local'), room('handoff', home, 'personal'), room('queue', studio, 'internal'), room('swap', makers, 'external'), room('council', makers, 'external')] }
  const labels = (request: Record<string, unknown> | undefined) => {
    const at = has.rooms.find(item => item.id === request?.room)
    return request?.networks ? { room_network: at?.network, room_scope: at?.scope } : {}
  }
  const fake = fixtureTransport({
    network_list: { ok: true, shared: false, networks },
    list_rooms: request => ({ ok: true, rooms: request?.networks ? has.rooms : has.rooms.filter(item => item.network === 'local').map(({ network, scope, ...item }) => item) }),
    read: request => ({ ok: true, messages: request?.room === 'garden' ? [post(1, 'Mine', { author: human, participant: undefined })] : ['swap', 'queue', 'handoff'].includes(String(request?.room)) ? has.messages : [], ...labels(request) }),
    status: request => ({ ok: true, status: [], ...labels(request) }),
    deliberation_state: request => request?.room !== 'council' ? fixture('52-deliberation_state_plain_room')
      : { ok: true, room_network: makers, deliberation: { kind: 'list', n: 2, round: 2, seats: ['fern', 'moss', 'ivy'].map(name => ({ kind: 'helper', name })), posted: [], outcome: 'agreed' } },
    deliberation_result: request => ({ ...agreed, ...labels(request) }),
    network_participant_list: { ok: true, network_participants: [] },
    quote_post: request => request?.network === studio || request?.assistants_may_read ? { ok: true, confirming: true } : request?.network === home ? { ok: true, queued: true, post_id: 'x' } : { ok: true, seq: 9 },
    ...overrides,
  })
  return { has, fake }
}
type Fake = ReturnType<typeof radio>['fake']
type Screen = ReturnType<typeof mount>
const flush = async () => { await flushPromises(); await vi.advanceTimersByTimeAsync(400); await flushPromises() }
async function open(fake: Fake, name: string) {
  const w = mount(RadioScreen, { attachTo: document.body, props: { words }, // The dialog says it has closed at the end of its transition, which a stub never ends.
    global: { stubs: { transition: false }, provide: { [radioTransport.key as symbol]: fake } } })
  mounted.push(w)
  await flushPromises()
  await w.findAll('.list-group-item').find(item => item.text().includes(name))!.trigger('click'); await flushPromises()
  return w
}
async function tick() { await vi.advanceTimersByTimeAsync(5000); await flushPromises() }
const button = (w: Screen, text: string) => w.findAll('button').filter(item => item.text() === text)
async function press(w: Screen, text: string, at = 0) { expect(button(w, text)[at], text).toBeDefined(); await button(w, text)[at]!.trigger('click'); await flush() }
/** The dialog is drawn at the end of the page, outside the screen. */
const dialog = () => document.querySelector<HTMLElement>('[role=dialog]')
const said = () => dialog()!.textContent!.replace(/\s+/g, ' ').replace(/[\u2068\u2069]/g, '')
const inside = (text: string) => [...dialog()!.querySelectorAll('button')].find(item => item.textContent!.trim() === text)
async function pressInside(text: string) { expect(inside(text), text).toBeDefined(); inside(text)!.click(); await flush() }
async function into(value: string) {
  const select = dialog()!.querySelector('select')!
  const option = [...select.options].find(item => item.textContent!.includes(value))!
  expect(option, value).toBeDefined()
  select.value = option.value; select.dispatchEvent(new Event('change')); await flush()
}
async function allow() { const tickBox = dialog()!.querySelector<HTMLInputElement>('input[type=checkbox]')!; tickBox.checked = !tickBox.checked; tickBox.dispatchEvent(new Event('change')); await flush() }
const brought = (fake: Fake) => fake.calls.filter(call => call.op === 'quote_post').map(call => call.request)

it('offers it on each message of a less trusted room, and nowhere else', async () => {
  const w = await open(radio().fake, 'swap')
  expect(button(w, 'Bring into…')).toHaveLength(3)
  expect(button(w, 'Select messages')).toHaveLength(1)
  for (const at of ['garden', 'handoff']) {
    await w.findAll('.list-group-item').find(item => item.text().includes(at))!.trigger('click'); await flushPromises()
    expect(w.findAll('.chat-bubble').length).toBeGreaterThan(0)
    expect(button(w, 'Bring into…')).toHaveLength(0)
    expect(button(w, 'Select messages')).toHaveLength(0)
  }
})
it('brings one message into the room the person picks, for people alone unless they say otherwise', async () => {
  const { fake } = radio()
  const w = await open(fake, 'swap')
  await press(w, 'Bring into…', 1)
  expect(dialog()!.querySelector('.modal-title')!.textContent).toBe('Bring a quote into another room')
  for (const text of ['Not this one', '“mara” · person', 'from “Mara”', 'unverified', 'From makers, room “swap”', 'External', 'people only', "It never starts an assistant's turn."]) expect(said()).toContain(text)
  expect([...dialog()!.querySelectorAll('option')].map(item => item.textContent!.replace(/[\u2068\u2069]/g, ''))).toEqual(['Choose a room', '“garden” · This computer', '“handoff” · Your computers (personal)', '“queue” · studio (internal)'])
  expect(dialog()!.querySelector<HTMLInputElement>('input[type=checkbox]')!.checked).toBe(false)
  expect(inside('Post the quote')!.disabled).toBe(true)
  await into('garden')
  expect(said()).toContain('You post as yourself.')
  expect(said()).toContain('Off: only people see it. On:')
  expect(said()).not.toContain('Radio asks you first')
  await pressInside('Post the quote')
  expect(brought(fake)).toEqual([{ from: 'swap', from_network: makers, messages: [3], room: 'garden', author: human }])
  expect(dialog()!.querySelector('[role=status]')!.textContent!.replace(/\s+/g, ' ')).toBe('The quote is in “garden”.')
  expect(inside('Post the quote')).toBeUndefined()
  await pressInside('Close')
  expect(dialog()).toBeNull()
})
it('says Radio asks first for an internal room and for a quote assistants may read, and that nothing is written yet', async () => {
  const { fake } = radio()
  const w = await open(fake, 'swap')
  await press(w, 'Bring into…')
  await into('queue')
  expect(said()).toContain('You post as “sam” from this computer, in studio. Radio asks you first, in its own alert.')
  await into('handoff')
  expect(said()).not.toContain('Radio asks you first')
  await allow()
  expect(said()).toContain('Radio asks you first, in its own alert, since assistants may read it.')
  expect(said()).toContain('assistants may read')
  await into('queue')
  expect(said().split('Radio asks you first')).toHaveLength(2)
  expect(said()).toContain('Off: only people see it, and the other computers in that room are asked to keep it from assistants. On:')
  await into('garden')
  await pressInside('Post the quote')
  expect(brought(fake)).toEqual([{ from: 'swap', from_network: makers, messages: [1], room: 'garden', author: human, assistants_may_read: true }])
  expect(dialog()!.querySelector('[role=status]')!.textContent!.replace(/\s+/g, ' ')).toBe("Radio asks you about this in its own alert, for two minutes once it shows. The quote goes into “garden” only once you choose Post there. If Radio no longer asks and it isn't in the room, post it again.")
  expect(inside('Post the quote')!.disabled).toBe(false)
  await into('handoff')
  expect(dialog()!.querySelector('[role=status]')).toBeNull()
})
it('says so when the quote waits for the computer that keeps the room, and sends the note', async () => {
  const { fake } = radio()
  const w = await open(fake, 'swap')
  await press(w, 'Bring into…')
  const note = dialog()!.querySelector<HTMLInputElement>('input[type=text]')!
  expect(note.maxLength).toBe(200)
  note.value = 'For the north bed'; note.dispatchEvent(new Event('input')); await flush()
  expect(dialog()!.querySelector('.card')!.textContent).toContain('For the north bed')
  await into('handoff')
  await pressInside('Post the quote')
  expect(brought(fake)).toMatchObject([{ room: 'handoff', network: home, note: 'For the north bed' }])
  expect(dialog()!.querySelector('[role=status]')!.textContent!.replace(/\s+/g, ' ')).toBe('The quote is on its way to “handoff”, which another computer keeps.')
})
it('brings several messages the person ticks, in their order, and says how many between are left out', async () => {
  const { fake } = radio()
  const w = await open(fake, 'swap')
  await w.get('textarea').setValue('A draft')
  await press(w, 'Select messages')
  expect(w.find('textarea').exists()).toBe(false)
  const rows = () => w.findAll('.col-lg-8 label.list-group-item')
  expect(rows().map(row => row.text()).every(text => !text.includes('Hidden words'))).toBe(true)
  expect(rows()).toHaveLength(3)
  expect(button(w, 'Bring back…')[0]!.element).toHaveProperty('disabled', true)
  await rows()[2]!.get('input').setValue(true)
  await rows()[0]!.get('input').setValue(true)
  expect(w.get('.col-lg-8 .card-footer').text()).toContain('2 selected')
  await press(w, 'Bring back…')
  expect(dialog()!.querySelector('.modal-title')!.textContent).toBe('Bring back 2 messages')
  expect([...dialog()!.querySelectorAll('blockquote > p')].map(item => item.textContent)).toEqual(['Any shade-tolerant greens?', 'Sorrel comes back.'])
  expect(said()).toContain('1 message between them left out')
  await into('garden')
  await pressInside('Post the quote')
  expect(brought(fake)).toEqual([{ from: 'swap', from_network: makers, messages: [1, 4], room: 'garden', author: human }])
  await pressInside('Close')
  expect(rows()).toHaveLength(0)
  expect((w.get('textarea').element as HTMLTextAreaElement).value).toBe('A draft')
})
it('keeps the ticks when Radio asks or the dialog is cancelled, and clears them on Clear and Done', async () => {
  const w = await open(radio().fake, 'swap')
  await press(w, 'Select messages')
  const ticked = () => w.findAll('.col-lg-8 label input').filter(item => (item.element as HTMLInputElement).checked).length
  await w.findAll('.col-lg-8 label input')[0]!.setValue(true)
  await press(w, 'Bring back…'); await pressInside('Cancel')
  expect(ticked()).toBe(1)
  await press(w, 'Bring back…'); await into('queue'); await pressInside('Post the quote'); await pressInside('Close')
  expect(ticked()).toBe(1)
  await press(w, 'Clear')
  expect(ticked()).toBe(0)
  await w.findAll('.col-lg-8 label input')[0]!.setValue(true)
  await press(w, 'Done')
  await press(w, 'Select messages')
  expect(ticked()).toBe(0)
})
it('keeps the ticks of a room while the person looks at another one, and none of them there', async () => {
  const w = await open(radio().fake, 'swap')
  const at = async (name: string) => { await w.findAll('.list-group-item').find(item => item.text().includes(name))!.trigger('click'); await flushPromises() }
  const ticks = () => w.findAll('.col-lg-8 label input').map(item => (item.element as HTMLInputElement).checked)
  await press(w, 'Select messages')
  await w.findAll('.col-lg-8 label input')[1]!.setValue(true)
  await at('queue')
  expect(ticks()).toEqual([])
  await press(w, 'Select messages')
  expect(ticks()).toEqual([false, false, false])
  await press(w, 'Done')
  await at('swap')
  expect(ticks()).toEqual([false, true, false])
})
it('clears the ticks of the room a quote came from, though another one opened meanwhile', async () => {
  let finish!: (answer: Record<string, unknown>) => void
  const { fake, has } = radio({ quote_post: () => new Promise(resolve => { finish = resolve }) })
  const w = await open(fake, 'swap')
  const at = async (name: string) => { await w.findAll('.list-group-item').find(item => item.text().includes(name))!.trigger('click'); await flushPromises() }
  const choosing = () => w.findAll('.col-lg-8 label input').map(item => (item.element as HTMLInputElement).checked)
  await at('queue'); await press(w, 'Select messages'); await w.findAll('.col-lg-8 label input')[1]!.setValue(true)
  await at('swap'); await press(w, 'Select messages'); await w.findAll('.col-lg-8 label input')[0]!.setValue(true)
  await press(w, 'Bring back…'); await into('garden')
  inside('Post the quote')!.click(); await flushPromises()
  const all = has.rooms
  has.rooms = all.filter(item => item.id === 'queue'); await tick()
  finish({ ok: true, seq: 9 }); await flush()
  has.rooms = all; await tick()
  await pressInside('Close')
  expect(w.get('.col-lg-8 .card-title').text()).toBe('queue')
  expect(choosing()).toEqual([false, true, false])
  await at('swap')
  expect(choosing()).toEqual([])
})
it('leaves the ticks of a room that opened meanwhile, when the person goes on to pick more of the one before', async () => {
  const { fake, has } = radio()
  const w = await open(fake, 'queue')
  await press(w, 'Select messages'); await w.findAll('.col-lg-8 label input')[1]!.setValue(true)
  await w.findAll('.list-group-item').find(item => item.text().includes('swap'))!.trigger('click'); await flushPromises()
  await press(w, 'Bring into…')
  has.rooms = has.rooms.filter(item => item.id === 'queue'); await tick()
  await pressInside('Pick more messages')
  expect(w.findAll('.col-lg-8 label input').map(item => (item.element as HTMLInputElement).checked)).toEqual([false, true, false])
})
it('goes from one message to several', async () => {
  const w = await open(radio().fake, 'swap')
  await press(w, 'Bring into…', 1)
  await pressInside('Pick more messages')
  expect(dialog()).toBeNull()
  expect(w.findAll('.col-lg-8 label input').map(item => (item.element as HTMLInputElement).checked)).toEqual([false, true, false])
})
it('takes at most 50 messages', async () => {
  const { fake, has } = radio()
  has.messages = Array.from({ length: 50 }, (_, index) => post(index + 1, `m${index + 1}`))
  const w = await open(fake, 'swap')
  has.messages.push(post(51, 'm51'))
  await tick()
  await press(w, 'Select messages')
  const boxes = w.findAll('.col-lg-8 label input')
  for (const box of boxes.slice(0, 50)) await box.setValue(true)
  expect(boxes).toHaveLength(51)
  expect((boxes[50]!.element as HTMLInputElement).disabled).toBe(true)
  expect((boxes[0]!.element as HTMLInputElement).disabled).toBe(false)
  expect(w.get('.col-lg-8 .card-footer').text()).toContain('A quote holds at most 50 messages.')
}, 30_000)
it('drops a message a moderator hides meanwhile, from the ticks and from the dialog', async () => {
  const { fake, has } = radio()
  const w = await open(fake, 'swap')
  await press(w, 'Select messages')
  await w.findAll('.col-lg-8 label input')[0]!.setValue(true)
  await press(w, 'Bring back…')
  await into('garden')
  has.messages = has.messages.map(message => message.seq === 1 ? { ...message, hidden: true, body: 'A moderator hid this message.' } : message)
  await tick()
  expect(said()).not.toContain('Any shade-tolerant greens?')
  expect(said()).toContain("What you chose can't be read here any more.")
  expect(inside('Post the quote')!.disabled).toBe(true)
  await pressInside('Cancel')
  expect(w.get('.col-lg-8 .card-footer').text()).toContain('0 selected')
})
it('never shows another room’s message under the number the person chose, and leaves the choosing with the room', async () => {
  const { fake, has } = radio()
  const w = await open(fake, 'swap')
  await press(w, 'Select messages')
  await w.findAll('.col-lg-8 label input')[0]!.setValue(true)
  await press(w, 'Bring back…')
  has.rooms = has.rooms.filter(item => item.id === 'queue')
  await tick()
  expect(w.get('.col-lg-8 .card-title').text()).toBe('queue')
  expect(w.findAll('.col-lg-8 label input')).toHaveLength(0)
  expect(said()).not.toContain('Any shade-tolerant greens?')
  expect(inside('Post the quote')!.disabled).toBe(true)
})
it('keeps the dialog and what it says when a poll fails', async () => {
  let busy = false
  const { fake, has } = radio({ list_rooms: request => busy ? { ok: false, error: 'busy' } : { ok: true, rooms: request?.networks ? has.rooms : has.rooms.filter(item => item.network === 'local') } })
  const w = await open(fake, 'swap')
  await press(w, 'Bring into…')
  await into('garden')
  busy = true; await tick()
  expect(w.find('.chat').exists()).toBe(false)
  expect(said()).toContain('Any shade-tolerant greens?')
  await pressInside('Post the quote')
  expect(said()).toContain('The quote is in “garden”.')
})
it('says why Radio refused, and what to do when it can’t be reached or read', async () => {
  let answer: 'unreachable' | Record<string, unknown> = { ok: false, error: 'the quote is too long; pick fewer messages' }
  const w = await open(radio({ quote_post: () => answer }).fake, 'swap')
  await press(w, 'Bring into…')
  await into('garden')
  const refused = () => dialog()!.querySelector('.invalid-feedback')?.textContent
  await pressInside('Post the quote')
  expect(refused()).toBe('This is too long for one quote. Choose fewer messages.')
  answer = 'unreachable'; await pressInside('Post the quote')
  expect(refused()).toBe("Radio isn't reachable, so nothing was brought in.")
  answer = { ok: true }; await pressInside('Post the quote')
  expect(refused()).toBe("Radio's answer couldn't be read; look in the room before you post the quote again.")
  await into('handoff')
  expect(refused()).toBeUndefined()
})
it('keeps a network’s name apart from the words around it in a refusal', async () => {
  const w = await open(radio({ quote_post: { ok: false, error: 'no such network' } }).fake, 'swap')
  await press(w, 'Bring into…')
  await into('queue')
  await pressInside('Post the quote')
  expect(dialog()!.querySelector('.invalid-feedback')?.textContent).toContain('\u2068studio\u2069')
})
it('says when there is no room to bring it into, or the rooms can’t be read', async () => {
  const none = radio()
  none.has.rooms = none.has.rooms.filter(item => item.id === 'swap')
  let w = await open(none.fake, 'swap')
  await press(w, 'Bring into…')
  expect(said()).toContain('You have no room that takes it. Open one on this computer first.')
  expect(dialog()!.querySelector('.alert-danger')).toBeNull()
  await pressInside('Cancel')
  let fail = false
  const { fake, has } = radio({ list_rooms: request => fail && request?.networks ? { ok: false, error: 'busy' } : { ok: true, rooms: request?.networks ? has.rooms : has.rooms.filter(item => item.network === 'local') } })
  w = await open(fake, 'swap')
  fail = true
  await press(w, 'Bring into…')
  expect(said()).toContain("Your networks' rooms can't be read now: busy")
  expect([...dialog()!.querySelectorAll('option')]).toHaveLength(2)
  await pressInside('Cancel')
  has.rooms = has.rooms.filter(item => item.network !== 'local')
  await press(w, 'Bring into…')
  expect(said()).toContain("Your networks' rooms can't be read now: busy")
  expect(said()).not.toContain('You have no room that takes it')
})
it('offers only this computer’s rooms while the networks’ marks can’t be read', async () => {
  let fail = false
  const { fake } = radio({ network_list: () => fail ? { ok: false, error: 'busy' } : { ok: true, shared: false, networks } })
  const w = await open(fake, 'swap')
  fail = true
  await press(w, 'Bring into…')
  expect(said()).toContain("Your networks can't be read now, so only this computer's rooms are here.")
  expect([...dialog()!.querySelectorAll('option')].map(item => item.textContent)).toEqual(['Choose a room', '“garden” · This computer'].map(text => expect.stringContaining(text.slice(0, 5))))
  expect(said()).toContain('From makers, room “swap”')
})
it('goes by the marks the networks have when it opens, not by those of the last poll', async () => {
  let scope = 'external'
  const { fake, has } = radio({ network_list: () => ({ ok: true, shared: false, networks: [...networks, network(id('d'), 'library', scope)] }) })
  has.rooms = has.rooms.map(item => item.id === 'swap' ? { ...item, shared_with: id('d') } : item)
  const w = await open(fake, 'swap')
  await press(w, 'Bring into…')
  expect(said()).toContain('queue')
  await pressInside('Cancel')
  // The network the room is shared with, then the room's own.
  scope = 'internal'
  await press(w, 'Bring into…')
  expect(said()).not.toContain('queue')
  await pressInside('Cancel')
  scope = 'external'
  has.rooms = has.rooms.map(item => item.id === 'swap' ? room('swap', makers, 'internal') : item)
  await press(w, 'Bring into…')
  expect(said()).not.toContain('queue')
  expect(dialog()!.querySelector('.badge')!.textContent).toBe('Internal')
})
it('brings back a deliberation’s result, and says what goes with it', async () => {
  const { fake } = radio()
  const w = await open(fake, 'council')
  await press(w, 'Bring back…')
  expect(dialog()!.querySelector('.modal-title')!.textContent).toBe('Bring back the whole result')
  for (const text of ['A proposal, not a decision. Agreed after 2 rounds.', 'Held out, so an agreement does not count them: “ivy”', 'Sorrel', 'Chard', "With it comes each seat's last turn in a finished round. Radio copies the result as it stands when you post.", 'From makers, room “council”']) expect(said()).toContain(text)
  // This seat objected and didn't hold out.
  expect(said()).not.toContain('“fern”')
  expect(inside('Pick more messages')).toBeUndefined()
  await into('queue')
  await pressInside('Post the quote')
  expect(brought(fake)).toEqual([{ from: 'council', from_network: makers, result: true, room: 'queue', network: studio, author: human }])
  expect(said()).toContain('Radio asks you about this')
})
it('shows no answer for a result nobody agreed on, and says what a refusal of a result means', async () => {
  const { fake } = radio({ deliberation_result: { ...agreed, room_network: makers, result: { ...agreed.result, outcome: 'deadlock' } }, quote_post: { ok: false, error: 'the quote is too long; pick fewer messages' } })
  const w = await open(fake, 'council')
  await press(w, 'Bring back…')
  expect(said()).toContain('No agreement: the seats stopped moving closer after 2 rounds.')
  expect(dialog()!.querySelector('blockquote')).toBeNull()
  await into('garden')
  await pressInside('Post the quote')
  expect(dialog()!.querySelector('.invalid-feedback')!.textContent).toBe('This result is too long for one quote.')
})
it('offers no result of the person’s own rooms, nor one that can’t be shown', async () => {
  const own = radio({ deliberation_state: request => request?.room === 'garden' ? { ok: true, deliberation: { kind: 'list', round: 2, seats: [], posted: [], outcome: 'agreed' } } : fixture('52-deliberation_state_plain_room'), deliberation_result: agreed })
  let w = await open(own.fake, 'garden')
  expect(button(w, 'Copy as text')).toHaveLength(1)
  expect(button(w, 'Bring back…')).toHaveLength(0)
  w = await open(radio({ deliberation_result: { ok: false, error: 'a moderator hid a turn of this deliberation' } }).fake, 'council')
  expect(button(w, 'Bring back…')).toHaveLength(0)
})
