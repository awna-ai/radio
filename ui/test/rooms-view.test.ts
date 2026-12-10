import { mount, flushPromises } from '@vue/test-utils'
import { afterEach, beforeEach, expect, it, vi } from 'vitest'
import RadioScreen from '../src/RadioScreen.vue'
import { radioTransport, type RadioTransport } from '../src/transport'
import { fixture, fixtureTransport } from './fake-transport'

const words = { deliberations: 'Panels', deliberation: 'Panel', thisComputer: 'this computer', person: 'sam' }
const mounted: ReturnType<typeof mount>[] = []
beforeEach(() => { localStorage.clear(); vi.useFakeTimers() })
afterEach(() => { mounted.splice(0).forEach(w => w.unmount()); vi.useRealTimers() })
function fakeRooms(overrides: Parameters<typeof fixtureTransport>[0] = {}) {
  return fixtureTransport({
    list_rooms: fixture('08-list_rooms'),
    deliberation_state: fixture('52-deliberation_state_plain_room'),
    read: request => request?.room === 'garden' ? fixture('09-read') : { ok: true, messages: [] },
    ...overrides,
  })
}
function screen(fake: RadioTransport = fakeRooms(), props = {}) {
  const wrapper = mount(RadioScreen, { props: { words, ...props }, global: { provide: { [radioTransport.key as symbol]: fake } } })
  mounted.push(wrapper)
  return wrapper
}
function room(w: ReturnType<typeof screen>, title: string) {
  const item = w.findAll('.list-group-item').find(item => item.text().includes(title))
  expect(item, `room ${title} is shown`).toBeDefined()
  return item!
}
function button(w: ReturnType<typeof screen>, title: string) {
  const item = w.findAll('button').find(item => item.text() === title)
  expect(item, `button ${title} is shown`).toBeDefined()
  return item!
}
function textarea(w: ReturnType<typeof screen>) {
  expect(w.find('textarea').exists()).toBe(true)
  return w.get('textarea')
}
async function tick() { await vi.advanceTimersByTimeAsync(5000); await flushPromises() }

it('shows recorded rooms messages status lines and local computer wording', async () => {
  const w = screen()
  await flushPromises()
  expect(room(w, 'Garden').classes()).toContain('active')
  expect(room(w, 'Garden').attributes('aria-current')).toBe('true')
  expect(room(w, 'Room on test-host').text()).toContain('No messages yet')
  expect(w.get('.chat-bubble').text()).toContain('Hello garden')
  expect(w.get('.chat-bubble-author').text()).toBe('juniper · helper')
  for (const line of ['juniper set mood: Ready', 'juniper cleared mood', 'You set plan: Plant seeds', 'plan · Plant seeds · You', 'on this computer']) expect(w.text()).toContain(line)
  expect(w.text()).not.toContain('New room')
})
it('counts unread rooms from the saved map and marks a clicked room seen', async () => {
  localStorage.setItem('radio-ui.seen.v1', JSON.stringify({ garden: 2, 'test-host': 0 }))
  const answer = fixture('08-list_rooms'); answer.rooms[1].created += 100
  const w = screen(fakeRooms({ list_rooms: answer }))
  await flushPromises()
  expect(room(w, 'Garden').text()).toContain('2 new')
  await room(w, 'Garden').trigger('click'); await flushPromises()
  expect(room(w, 'Garden').text()).not.toContain('new')
  expect(JSON.parse(localStorage.getItem('radio-ui.seen.v1')!).garden).toBe(4)
})
it('starts with no unread badges on the first run', async () => {
  const w = screen(); await flushPromises()
  expect(w.find('.badge.bg-primary').exists()).toBe(false)
  expect(JSON.parse(localStorage.getItem('radio-ui.seen.v1')!)).toEqual({ garden: 4, 'test-host': 0 })
})
it('labels an open panel and remembers plain rooms across polls', async () => {
  const rooms = fixture('08-list_rooms'); rooms.rooms.push({ ...rooms.rooms[0], id: 'council', title: 'Council' })
  const panel = fixture('47-deliberation_state')
  const fake = fakeRooms({ list_rooms: rooms, deliberation_state: request => request?.room === 'council' ? panel : fixture('52-deliberation_state_plain_room') })
  const w = screen(fake); await flushPromises()
  expect(room(w, 'Council').text()).toContain('Panel')
  expect(room(w, 'Council').text()).toContain('in progress')
  expect(room(w, 'Council').text()).toContain('Round 1 · 1 of 2 has posted')
  expect(room(w, 'Garden').text()).not.toContain('Panel')
  panel.deliberation.outcome = 'agreed'
  await tick()
  expect(room(w, 'Council').text()).toContain('Panel')
  expect(room(w, 'Council').text()).not.toContain('in progress')
  expect(fake.calls.filter(c => c.op === 'deliberation_state' && c.request?.room === 'garden')).toHaveLength(1)
})
it('polls after completion reads since the last message and stops on unmount', async () => {
  const answer = fixture('09-read')
  const fake = fakeRooms({ read: request => request?.since ? { ok: true, messages: [{ ...answer.messages[0], seq: 5, body: 'New reply' }] } : answer })
  const w = screen(fake); await flushPromises()
  await tick()
  expect(fake.calls.filter(c => c.op === 'list_rooms')).toHaveLength(2)
  expect(fake.calls).toContainEqual({ op: 'read', request: { room: 'garden', since: 4 } })
  expect(w.text()).toContain('New reply')
  w.unmount(); const count = fake.calls.length
  await vi.advanceTimersByTimeAsync(20000)
  expect(fake.calls).toHaveLength(count)
})
it('drops an old room read that finishes after switching rooms', async () => {
  let finish!: (answer: unknown) => void
  const fake = fakeRooms()
  const transport: RadioTransport = { call: (op, request) => op === 'read' && request?.since ? new Promise(resolve => { finish = resolve }) : fake.call(op, request) }
  const w = screen(transport); await flushPromises(); await tick()
  await room(w, 'Room on test-host').trigger('click'); await flushPromises()
  expect(fake.calls).toContainEqual({ op: 'read', request: { room: 'test-host' } })
  finish({ ok: true, messages: [{ ...fixture('09-read').messages[0], seq: 5, body: 'Old late reply' }] })
  await flushPromises()
  expect(w.text()).not.toContain('Old late reply')
  expect(w.find('.chat-bubble').exists()).toBe(false)
})
it('sends the exact text as the person clears it and reads immediately', async () => {
  const fake = fakeRooms(); const w = screen(fake); await flushPromises()
  await textarea(w).setValue(' Hi ')
  await button(w, 'Send').trigger('click'); await flushPromises()
  expect(fake.calls).toContainEqual({ op: 'post', request: { room: 'garden', author: { kind: 'human', name: 'sam' }, body: ' Hi ' } })
  expect((textarea(w).element as HTMLTextAreaElement).value).toBe('')
  expect(fake.calls).toContainEqual({ op: 'read', request: { room: 'garden', since: 4 } })
  await textarea(w).setValue('Hi')
  await textarea(w).trigger('keydown', { key: 'Enter', ctrlKey: true }); await flushPromises()
  expect(fake.calls.filter(c => c.op === 'post')).toHaveLength(2)
  await textarea(w).setValue('Again')
  await textarea(w).trigger('keydown', { key: 'Enter', metaKey: true }); await flushPromises()
  expect(fake.calls.filter(c => c.op === 'post')).toHaveLength(3)
})
it('disables whitespace and messages over the UTF eight byte limit', async () => {
  const w = screen(); await flushPromises()
  await textarea(w).setValue(' \n ')
  expect(button(w, 'Send').attributes('disabled')).toBeDefined()
  await textarea(w).setValue('a'.repeat(4097))
  expect(button(w, 'Send').attributes('disabled')).toBeDefined()
  expect(w.get('.form-hint').text()).toBe('A message can be at most 4 KB.')
  expect(w.get('.form-hint').classes()).toContain('text-danger')
  await textarea(w).setValue('é'.repeat(2048))
  expect(button(w, 'Send').attributes('disabled')).toBeUndefined()
  await textarea(w).setValue('é'.repeat(2048) + 'a')
  expect(button(w, 'Send').attributes('disabled')).toBeDefined()
})
it.each([[fixture('12-post_refused'), 'Radio refused it: not a member'], ['unreachable', "Radio isn't reachable, so nothing was sent."]])('keeps text after a failed post', async (answer, message) => {
  const w = screen(fakeRooms({ post: answer })); await flushPromises()
  await textarea(w).setValue('Hi'); await button(w, 'Send').trigger('click'); await flushPromises()
  expect(w.get('.invalid-feedback').text()).toBe(message)
  expect((textarea(w).element as HTMLTextAreaElement).value).toBe('Hi')
  await textarea(w).setValue('Changed')
  expect(w.find('.invalid-feedback').exists()).toBe(false)
})
it('shows the stopped state and switches to the log', async () => {
  const w = screen(fakeRooms({ list_rooms: 'unreachable' })); await flushPromises()
  expect(w.text()).toContain("Radio isn't running")
  expect(w.text()).toContain('Rooms are saved, but no one can post until Radio starts again.')
  expect(w.text()).not.toContain('Start Radio')
  await button(w, 'See the log').trigger('click')
  expect(w.emitted('update:tab')).toEqual([['status']])
  expect(w.findAll('.nav-link')[3].classes()).toContain('active')
})
it('calls the optional start handler and recovers on the next poll', async () => {
  let reachable = false
  const start = vi.fn()
  const w = screen(fakeRooms({ list_rooms: () => reachable ? fixture('08-list_rooms') : 'unreachable' }), { onStartRadio: start })
  await flushPromises(); await button(w, 'Start Radio').trigger('click')
  expect(start).toHaveBeenCalledOnce()
  reachable = true; await tick()
  expect(room(w, 'Garden').exists()).toBe(true)
  expect(w.text()).not.toContain("Radio isn't running")
})
it.each([[{ ok: false, error: 'not allowed' }, "Rooms can't be shown", 'not allowed'], [{ ok: true, rooms: [] }, 'No rooms yet', 'Rooms appear here when an assistant or an app opens one. You can also open one yourself.']])('shows refused or empty lists', async (answer, title, description) => {
  const w = screen(fakeRooms({ list_rooms: answer })); await flushPromises()
  expect(w.text()).toContain(title); expect(w.text()).toContain(description)
})
it('shows loading until the list settles', async () => {
  let finish!: (answer: unknown) => void
  const fake = fakeRooms()
  const w = screen({ call: (op, request) => op === 'list_rooms' ? new Promise(resolve => { finish = resolve }) : fake.call(op, request) })
  expect(w.text()).toContain('Loading rooms…')
  finish(fixture('08-list_rooms')); await flushPromises()
  expect(w.text()).not.toContain('Loading rooms…')
})
it('renders room titles and messages as text', async () => {
  const rooms = fixture('08-list_rooms'); rooms.rooms[0].title = '<i>y</i>'
  const messages = fixture('09-read'); messages.messages[0].body = '<b>x</b>'
  const w = screen(fakeRooms({ list_rooms: rooms, read: messages })); await flushPromises()
  expect(w.text()).toContain('<i>y</i>'); expect(w.text()).toContain('<b>x</b>')
  expect(w.find('b').exists()).toBe(false); expect(w.find('i').exists()).toBe(false)
})

it('keeps the list usable while the first conversation read is pending', async () => {
  let finish!: (answer: unknown) => void
  const fake = fakeRooms()
  const w = screen({ call: (op, request) => op === 'read' && request?.room === 'garden' && request.limit === undefined
    ? new Promise(resolve => { finish = resolve }) : fake.call(op, request) })
  await flushPromises()
  await room(w, 'Room on test-host').trigger('click'); await flushPromises()
  finish(fixture('09-read')); await flushPromises()
  expect(w.get('.col-lg-8 .card-title').text()).toBe('Room on test-host')
  expect(w.text()).not.toContain('Hello garden')
})
it('waits for a cycle to finish before scheduling another', async () => {
  let finish!: (answer: unknown) => void
  const fake = fakeRooms()
  let lists = 0
  const w = screen({ call: (op, request) => op === 'list_rooms' ? (lists++, new Promise(resolve => { finish = resolve })) : fake.call(op, request) })
  await vi.advanceTimersByTimeAsync(20000)
  expect(lists).toBe(1)
  expect(fake.calls.filter(c => c.op === 'read')).toHaveLength(0)
  finish(fixture('08-list_rooms')); await flushPromises()
  const count = fake.calls.length
  await vi.advanceTimersByTimeAsync(4999)
  expect(fake.calls).toHaveLength(count)
  expect(lists).toBe(1)
  await vi.advanceTimersByTimeAsync(1)
  expect(lists).toBe(2)
  w.unmount()
  finish(fixture('08-list_rooms')); await flushPromises()
})
it('limits room detail requests to four at a time and caches previews', async () => {
  const list = fixture('08-list_rooms')
  list.rooms = Array.from({ length: 8 }, (_, i) => ({ ...list.rooms[0], id: `room-${i}` }))
  const fake = fakeRooms({ list_rooms: list })
  const pending: (() => void)[] = []
  let active = 0; let maximum = 0
  const w = screen({ call: async (op, request) => {
    if (op === 'deliberation_state' || (op === 'read' && request?.limit === 1)) {
      active++; maximum = Math.max(maximum, active)
      await new Promise<void>(resolve => pending.push(() => { active--; resolve() }))
    }
    return fake.call(op, request)
  } })
  await flushPromises()
  expect(active).toBe(4)
  while (pending.length) { pending.splice(0).forEach(finish => finish()); await flushPromises() }
  expect(maximum).toBe(4)
  expect(fake.calls.filter(c => c.op === 'read' && c.request?.limit === 1)).toHaveLength(8)
  await tick()
  expect(pending).toHaveLength(0)
  expect(fake.calls.filter(c => c.op === 'read' && c.request?.limit === 1)).toHaveLength(8)
  w.unmount()
})
it('retries unknown panel kinds but does not cache failures as plain rooms', async () => {
  let retry = false
  const fake = fakeRooms({ deliberation_state: () => retry ? fixture('47-deliberation_state') : 'unreachable' })
  const w = screen(fake); await flushPromises()
  expect(room(w, 'Garden').text()).not.toContain('Panel')
  retry = true; await tick()
  expect(room(w, 'Garden').text()).toContain('Panel')
})
it('opens the first remaining room when the selected room disappears', async () => {
  const list = fixture('08-list_rooms')
  const w = screen(fakeRooms({ list_rooms: () => list })); await flushPromises()
  list.rooms.shift(); await tick()
  expect(room(w, 'Room on test-host').attributes('aria-current')).toBe('true')
  expect(w.get('.col-lg-8 .card-title').text()).toBe('Room on test-host')
})
it('keeps only the newest five hundred messages while paging forward', async () => {
  const message = fixture('09-read').messages[0]
  const fake = fakeRooms({ read: request => {
    if (request?.limit === 1) return { ok: true, messages: [{ ...message, seq: 4 }] }
    if (request?.since === 500) return { ok: true, messages: [{ ...message, seq: 501, body: 'Last reply' }] }
    return { ok: true, messages: Array.from({ length: 500 }, (_, i) => ({ ...message, seq: i + 1, body: `Reply ${i + 1}` })) }
  } })
  const w = screen(fake); await flushPromises()
  expect(w.findAll('.chat-bubble')).toHaveLength(500)
  expect(w.findAll('.chat-bubble-body')[0].text()).toBe('Reply 2')
  expect(w.findAll('.chat-bubble-body').at(-1)!.text()).toBe('Last reply')
  expect(fake.calls).toContainEqual({ op: 'read', request: { room: 'garden', since: 500 } })
})
it('disables sending while a post is in flight', async () => {
  let finish!: (answer: unknown) => void
  const fake = fakeRooms()
  let posts = 0
  const w = screen({ call: (op, request) => op === 'post' ? (posts++, new Promise(resolve => { finish = resolve })) : fake.call(op, request) })
  await flushPromises(); await textarea(w).setValue('Hi'); await button(w, 'Send').trigger('click')
  expect(button(w, 'Send').attributes('disabled')).toBeDefined()
  await textarea(w).trigger('keydown', { key: 'Enter', ctrlKey: true })
  expect(posts).toBe(1)
  finish(fixture('04-post')); await flushPromises()
})
it('shows an unreadable list error as text', async () => {
  const w = screen(fakeRooms({ list_rooms: { ok: true, rooms: 'wrong' } })); await flushPromises()
  expect(w.get('.alert-danger').text()).toContain("Rooms can't be shown")
  expect(w.text()).toContain('Radio sent an answer this screen cannot read')
})
