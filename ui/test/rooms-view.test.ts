import { mount, flushPromises } from '@vue/test-utils'
import { afterEach, beforeEach, expect, it, vi } from 'vitest'
import RadioScreen from '../src/RadioScreen.vue'
import { radioTransport, type RadioTransport } from '../src/transport'
import { useRooms } from '../src/views/useRooms'
import { fixture, fixtureTransport, ownRooms } from './fake-transport'

const reader = { kind: 'human', name: 'sam' }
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
function screen(fake: RadioTransport = fakeRooms(), props = {}, attachTo?: HTMLElement) {
  const wrapper = mount(RadioScreen, { attachTo, props: { words, ...props }, global: { provide: { [radioTransport.key as symbol]: fake } } })
  mounted.push(wrapper)
  return wrapper
}
/** Rooms with nothing drawn, since hundreds of bubbles take seconds on a busy computer. */
function undrawnRooms(fake: RadioTransport) {
  let rooms!: ReturnType<typeof useRooms>
  mounted.push(mount({ setup() { rooms = useRooms(fake, () => 'sam'); return () => null } }))
  return rooms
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
  for (const line of ['juniper · helper set mood: Ready', 'juniper · helper cleared mood', 'You set plan: Plant seeds', 'plan · Plant seeds · You', 'on this computer']) expect(w.text()).toContain(line)
  expect(w.get('.col-lg-4 .card-header .card-actions button').text()).toBe('New room')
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
  expect(fake.calls.filter(ownRooms)).toHaveLength(2)
  expect(fake.calls).toContainEqual({ op: 'read', request: { room: 'garden', reader, since: 4 } })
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
  expect(fake.calls).toContainEqual({ op: 'read', request: { room: 'test-host', reader } })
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
  expect(fake.calls).toContainEqual({ op: 'read', request: { room: 'garden', reader, since: 4 } })
  await textarea(w).setValue('Hi')
  await textarea(w).trigger('keydown', { key: 'Enter', ctrlKey: true }); await flushPromises()
  expect(fake.calls.filter(c => c.op === 'post')).toHaveLength(2)
  await textarea(w).setValue('Again')
  await textarea(w).trigger('keydown', { key: 'Enter', metaKey: true }); await flushPromises()
  expect(fake.calls.filter(c => c.op === 'post')).toHaveLength(3)
})
it('clears a sent draft after switching rooms while the post is pending', async () => {
  let finish!: (answer: unknown) => void
  const fake = fakeRooms()
  const w = screen({ call: (op, request) => op === 'post' ? new Promise(resolve => { finish = resolve }) : fake.call(op, request) })
  await flushPromises(); await textarea(w).setValue('Hi'); await button(w, 'Send').trigger('click')
  await room(w, 'Room on test-host').trigger('click'); await flushPromises()
  finish(fixture('04-post')); await flushPromises()
  await room(w, 'Garden').trigger('click'); await flushPromises()
  expect((textarea(w).element as HTMLTextAreaElement).value).toBe('')
})
it('keeps a newer draft after returning to a room while the post is pending', async () => {
  let finish!: (answer: unknown) => void
  const fake = fakeRooms()
  const w = screen({ call: (op, request) => op === 'post' ? new Promise(resolve => { finish = resolve }) : fake.call(op, request) })
  await flushPromises(); await textarea(w).setValue('Hi'); await button(w, 'Send').trigger('click')
  const composer = textarea(w).element
  await room(w, 'Room on test-host').trigger('click'); await flushPromises()
  await room(w, 'Garden').trigger('click'); await flushPromises()
  expect(textarea(w).element).not.toBe(composer)
  expect(textarea(w).attributes('readonly')).toBeUndefined()
  await textarea(w).setValue('Hi there')
  finish(fixture('04-post')); await flushPromises()
  expect((textarea(w).element as HTMLTextAreaElement).value).toBe('Hi there')
})
it('clears a sent draft after a failed list poll unmounts the composer', async () => {
  let finish!: (answer: unknown) => void
  let reachable = true
  const fake = fakeRooms({ list_rooms: () => reachable ? fixture('08-list_rooms') : 'unreachable' })
  const w = screen({ call: (op, request) => op === 'post' ? new Promise(resolve => { finish = resolve }) : fake.call(op, request) })
  await flushPromises(); await textarea(w).setValue('Hi'); await button(w, 'Send').trigger('click')
  reachable = false; await tick()
  expect(w.get('.alert-warning').text()).toContain("Radio isn't running")
  finish(fixture('04-post')); await flushPromises()
  reachable = true; await tick()
  expect((textarea(w).element as HTMLTextAreaElement).value).toBe('')
})
it.each([false, true])('keeps the draft without posting on Enter with shiftKey %s', async shiftKey => {
  const fake = fakeRooms(); const w = screen(fake); await flushPromises()
  await textarea(w).setValue('Hi')
  await textarea(w).trigger('keydown', { key: 'Enter', shiftKey }); await flushPromises()
  expect(fake.calls.filter(call => call.op === 'post')).toHaveLength(0)
  expect((textarea(w).element as HTMLTextAreaElement).value).toBe('Hi')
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
it.each([[fixture('12-post_refused'), 'Radio refused it: not a member'], ['unreachable', "Radio isn't reachable, so nothing was sent."], [{ ok: true, seq: 'wrong' }, "Radio's answer couldn't be read; check the room before sending again."]])('keeps text after a failed post', async (answer, message) => {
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
  const w = screen({ call: (op, request) => ownRooms({ op, request }) ? new Promise(resolve => { finish = resolve }) : fake.call(op, request) })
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
  const w = screen({ call: (op, request) => ownRooms({ op, request }) ? (lists++, new Promise(resolve => { finish = resolve })) : fake.call(op, request) })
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
    if (request?.since === undefined) return { ok: true, messages: [{ ...message, seq: 1, body: 'Reply 1' }] }
    if (request.since === 501) return { ok: true, messages: [{ ...message, seq: 502, body: 'Last reply' }] }
    return { ok: true, messages: Array.from({ length: 500 }, (_, i) => ({ ...message, seq: i + 2, body: `Reply ${i + 2}` })) }
  } })
  const { messages } = undrawnRooms(fake); await flushPromises(); await tick()
  expect(messages.value).toHaveLength(500)
  expect(messages.value[0]!.body).toBe('Reply 3')
  expect(messages.value.at(-1)!.body).toBe('Last reply')
  expect(fake.calls).toContainEqual({ op: 'read', request: { room: 'garden', reader, since: 501 } })
})
it('disables sending while a post is in flight', async () => {
  let finish!: (answer: unknown) => void
  const fake = fakeRooms()
  let posts = 0
  const w = screen({ call: (op, request) => op === 'post' ? (posts++, new Promise(resolve => { finish = resolve })) : fake.call(op, request) })
  await flushPromises(); await textarea(w).setValue('Hi'); await button(w, 'Send').trigger('click')
  expect(button(w, 'Send').attributes('disabled')).toBeDefined()
  expect(textarea(w).attributes('readonly')).toBeDefined()
  await textarea(w).trigger('keydown', { key: 'Enter', ctrlKey: true })
  expect(posts).toBe(1)
  finish(fixture('04-post')); await flushPromises()
  expect(textarea(w).attributes('readonly')).toBeUndefined()
})
it('shows an unreadable list error as text', async () => {
  const w = screen(fakeRooms({ list_rooms: { ok: true, rooms: 'wrong' } })); await flushPromises()
  expect(w.get('.alert-danger').text()).toContain("Rooms can't be shown")
  expect(w.text()).toContain('Radio sent an answer this screen cannot read')
})

it('keeps the draft after a failed post and a failed list poll', async () => {
  let reachable = true
  const w = screen(fakeRooms({ list_rooms: () => reachable ? fixture('08-list_rooms') : 'unreachable', post: 'unreachable' }))
  await flushPromises(); await textarea(w).setValue('Hi')
  reachable = false
  await button(w, 'Send').trigger('click'); await flushPromises(); await tick()
  expect(w.get('.alert-warning').text()).toContain("Radio isn't running")
  reachable = true; await tick()
  expect((textarea(w).element as HTMLTextAreaElement).value).toBe('Hi')
})
it('keeps a separate draft for each room and clears only the sent draft', async () => {
  const w = screen(); await flushPromises(); await textarea(w).setValue('Hi')
  await room(w, 'Room on test-host').trigger('click'); await flushPromises()
  expect((textarea(w).element as HTMLTextAreaElement).value).toBe('')
  await textarea(w).setValue('Ready')
  await room(w, 'Garden').trigger('click'); await flushPromises()
  expect((textarea(w).element as HTMLTextAreaElement).value).toBe('Hi')
  await button(w, 'Send').trigger('click'); await flushPromises()
  await room(w, 'Room on test-host').trigger('click'); await flushPromises()
  expect((textarea(w).element as HTMLTextAreaElement).value).toBe('Ready')
  await room(w, 'Garden').trigger('click'); await flushPromises()
  expect((textarea(w).element as HTMLTextAreaElement).value).toBe('')
})

it('uses full size bubble avatars and small stacked header avatars', async () => {
  const w = screen(); await flushPromises()
  expect(w.get('.chat-bubbles .avatar').classes()).not.toContain('avatar-sm')
  expect(w.get('.avatar-list .avatar').classes()).toContain('avatar-sm')
})

it('reserves You and right hand bubbles for the host person name', async () => {
  const message = fixture('09-read').messages[0]
  const line = fixture('10-status').status[0]
  const w = screen(fakeRooms({
    read: { ok: true, messages: [
      { ...message, seq: 1, author: { kind: 'human', name: 'sam' } },
      { ...message, seq: 2, author: { kind: 'human', name: 'wren' } },
      { ...message, seq: 3, kind: 'status_set', author: { kind: 'human', name: 'wren' }, body: 'Ready' },
    ] },
    status: { ok: true, status: [line, { ...line, key: 'mood', set_by: { kind: 'human', name: 'wren' } }] },
  })); await flushPromises()
  const bubbles = w.findAll('.chat-bubble')
  expect(bubbles[0].classes()).toContain('chat-bubble-me')
  expect(bubbles[0].get('.chat-bubble-author').text()).toBe('You')
  expect(bubbles[0].element.closest('.row.align-items-end')?.textContent).toContain('Y')
  expect(bubbles[1].classes()).not.toContain('chat-bubble-me')
  expect(bubbles[1].get('.chat-bubble-author').text()).toBe('wren · person')
  const row = w.findAll('.chat-bubbles > .row')[1]
  expect(row.classes()).not.toContain('justify-content-end')
  expect(row.get('.avatar').text()).toBe('W')
  expect(row.get('.avatar').classes()).toContain('bg-cyan-lt')
  expect(w.get('.chat-bubbles .text-center').text()).toBe('wren · person set Ready')
  expect(room(w, 'Garden').text()).toContain('wren · person set Ready')
  const badges = w.findAll('.col-lg-8 .badge')
  expect(badges[0].text()).toContain('You')
  expect(badges[0].classes()).toContain('bg-yellow-lt')
  expect(badges[1].text()).toBe('mood · ' + line.line + ' · wren · person')
  expect(badges[1].classes()).toContain('bg-cyan-lt')
})

it('updates the preview and bubble when the host person name changes', async () => {
  const message = fixture('09-read').messages[0]
  const w = screen(fakeRooms({ read: { ok: true, messages: [
    { ...message, kind: 'post', author: { kind: 'human', name: 'wren' } },
  ] } })); await flushPromises()
  expect(room(w, 'Garden').text()).toContain('wren · person: Hello garden')
  expect(w.get('.chat-bubble').classes()).not.toContain('chat-bubble-me')
  expect(w.get('.chat-bubble-author').text()).toBe('wren · person')
  await w.setProps({ words: { ...words, person: 'wren' } }); await flushPromises()
  expect(room(w, 'Garden').text()).toContain('You: Hello garden')
  expect(room(w, 'Garden').text()).not.toContain('wren')
  expect(w.get('.chat-bubble').classes()).toContain('chat-bubble-me')
  expect(w.get('.chat-bubble-author').text()).toBe('You')
})

it('stops catch up after ten full pages and keeps the newest five hundred', async () => {
  let reads = 0
  let catchingUp = false
  const message = fixture('09-read').messages[0]
  const fake = fakeRooms({ read: request => {
    if (request?.limit === 1 || !catchingUp) return { ok: true, messages: [] }
    reads++
    // Stop an unbounded implementation so the assertion can report the extra request.
    if (reads > 10) throw new Error('Too many reads')
    const since = Number(request?.since ?? 0)
    return { ok: true, messages: Array.from({ length: 500 }, (_, i) => ({ ...message, seq: since + i + 1 })) }
  } })
  const { messages } = undrawnRooms(fake); await flushPromises()
  catchingUp = true; await tick()
  expect(reads).toBe(10)
  expect(messages.value).toHaveLength(500)
  expect(messages.value[0]!.seq).toBe(4501)
  expect(JSON.parse(localStorage.getItem('radio-ui.seen.v1')!).garden).toBe(5000)
})

it('does not lower seen when the open room read is empty', async () => {
  localStorage.setItem('radio-ui.seen.v1', JSON.stringify({ garden: 4 }))
  const w = screen(fakeRooms({ read: { ok: true, messages: [] } })); await flushPromises(); await tick()
  expect(w.find('.chat-bubble').exists()).toBe(false)
  expect(JSON.parse(localStorage.getItem('radio-ui.seen.v1')!).garden).toBe(4)
})

it('does nothing when the open room is clicked again', async () => {
  const fake = fakeRooms(); const w = screen(fake); await flushPromises()
  await textarea(w).setValue('Hi')
  const reads = fake.calls.filter(call => call.op === 'read').length
  await room(w, 'Garden').trigger('click'); await flushPromises()
  expect(fake.calls.filter(call => call.op === 'read')).toHaveLength(reads)
  expect((textarea(w).element as HTMLTextAreaElement).value).toBe('Hi')
})

it('shows a conversation status refusal and removes it after recovery', async () => {
  let refused = true
  const w = screen(fakeRooms({ status: () => refused ? { ok: false, error: 'no such room' } : fixture('10-status') }))
  await flushPromises()
  expect(w.get('.col-lg-8 .card .alert-danger').text()).toBe('no such room')
  expect(w.get('.chat-bubble-body').text()).toBe('Hello garden')
  refused = false; await tick()
  expect(w.find('.col-lg-8 .card .alert-danger').exists()).toBe(false)
  expect(w.text()).toContain('plan · Plant seeds · You')
})

function field(w: ReturnType<typeof screen>, label: string) {
  const name = w.findAll('label').find(item => item.text() === label)
  expect(name, `field ${label} is shown`).toBeDefined()
  return w.get<HTMLInputElement>(`input[id="${name!.attributes('for')}"]`)
}
async function newRoom(w: ReturnType<typeof screen>, title = 'Garden Party') {
  await flushPromises()
  await button(w, 'New room').trigger('click')
  await field(w, 'Title').setValue(title)
}
function createdList(id = 'garden-party', title = 'Garden Party') {
  const list = fixture('08-list_rooms')
  list.rooms.push({ ...list.rooms[0], id, title, last_seq: 0 })
  return list
}

it('opens the new room form above the list and focuses its title', async () => {
  const w = screen(fakeRooms(), {}, document.body)
  await flushPromises(); await button(w, 'New room').trigger('click')
  expect(w.get('.col-lg-4 > form.mb-3 .card-title').text()).toBe('New room')
  expect(document.activeElement).toBe(field(w, 'Title').element)
  expect(room(w, 'Garden').exists()).toBe(true)
  expect(field(w, 'Title').attributes('maxlength')).toBe('120')
  expect(field(w, 'Room id').attributes()).toMatchObject({ maxlength: '64', autocomplete: 'off', spellcheck: 'false' })
  w.unmount()
})
it('follows the title until the room id is edited and follows again after clearing it', async () => {
  const w = screen(); await newRoom(w)
  expect(field(w, 'Room id').element.value).toBe('garden-party')
  await field(w, 'Room id').setValue('porch'); await field(w, 'Title').setValue('Garden Party again')
  expect(field(w, 'Room id').element.value).toBe('porch')
  await field(w, 'Room id').setValue(''); await field(w, 'Title').setValue('Porch notes')
  expect(field(w, 'Room id').element.value).toBe('porch-notes')
})
it('opens the created room immediately without waiting for the poll timer', async () => {
  let created = false
  const fake = fakeRooms({
    create_room: () => { created = true; return fixture('03-create_room') },
    list_rooms: () => created ? createdList() : fixture('08-list_rooms'),
  })
  const w = screen(fake); await newRoom(w, '  Garden Party  ')
  await w.get('form').trigger('submit'); await flushPromises()
  expect(fake.calls.filter(c => c.op === 'create_room')).toEqual([{ op: 'create_room', request: { room: 'garden-party', title: '  Garden Party  ' } }])
  expect(fake.calls.filter(ownRooms)).toHaveLength(2)
  expect(w.find('form').exists()).toBe(false)
  expect(room(w, 'Garden Party').classes()).toContain('active')
})
it('waits for the old list before polling again and keeps the newly created room pending', async () => {
  let finish!: (answer: Record<string, unknown>) => void
  let lists = 0; let active = 0; let maximum = 0
  const fake = fakeRooms({ list_rooms: async request => {
    if (request?.networks) return createdList()
    lists++; active++; maximum = Math.max(maximum, active)
    const answer = lists === 2 ? await new Promise<Record<string, unknown>>(resolve => { finish = resolve })
      : lists > 2 ? createdList() : fixture('08-list_rooms')
    active--; return answer
  } })
  const w = screen(fake); await newRoom(w)
  await tick()
  await w.get('form').trigger('submit'); await flushPromises()
  expect(lists).toBe(2)
  expect(room(w, 'Garden').classes()).toContain('active')
  finish(fixture('08-list_rooms')); await flushPromises()
  expect(room(w, 'Garden').classes()).toContain('active')
  await vi.advanceTimersByTimeAsync(0); await flushPromises()
  expect(lists).toBe(3)
  expect(room(w, 'Garden Party').classes()).toContain('active')
  expect(maximum).toBe(1)
  await vi.advanceTimersByTimeAsync(4999); await flushPromises()
  expect(lists).toBe(3)
  await vi.advanceTimersByTimeAsync(1); await flushPromises()
  expect(lists).toBe(4)
})
it('keeps a second created room pending while the first room read is in flight', async () => {
  let finish!: (answer: Record<string, unknown>) => void
  const list = fixture('08-list_rooms')
  const fake = fakeRooms({
    create_room: request => {
      list.rooms.push({ ...list.rooms[0], id: String(request?.room), title: String(request?.title), last_seq: 0 })
      return fixture('03-create_room')
    },
    list_rooms: () => ({ ...list, rooms: [...list.rooms] }),
    read: request => request?.room === 'first'
      ? new Promise(resolve => { finish = resolve }) : { ok: true, messages: [] },
  })
  const w = screen(fake); await newRoom(w, 'First')
  await w.get('form').trigger('submit'); await flushPromises()
  expect(room(w, 'First').classes()).toContain('active')
  expect(fake.calls).toContainEqual({ op: 'read', request: { room: 'first', reader } })
  await newRoom(w, 'Second'); await w.get('form').trigger('submit'); await flushPromises()
  finish({ ok: true, messages: [] }); await flushPromises()
  await vi.advanceTimersByTimeAsync(0); await flushPromises()
  expect(room(w, 'Second').classes()).toContain('active')
})
it('keeps one poll chain after opening a created room immediately', async () => {
  let created = false
  const fake = fakeRooms({
    create_room: () => { created = true; return fixture('03-create_room') },
    list_rooms: () => created ? createdList() : fixture('08-list_rooms'),
  })
  const w = screen(fake); await newRoom(w)
  await w.get('form').trigger('submit'); await flushPromises()
  expect(room(w, 'Garden Party').classes()).toContain('active')
  const lists = fake.calls.filter(ownRooms).length
  for (let step = 1; step <= 4; step++) {
    await tick()
    expect(fake.calls.filter(ownRooms)).toHaveLength(lists + step)
  }
})
it('opens a room from the empty state in place of the empty card', async () => {
  let created = false
  const list = createdList('porch', 'Porch'); list.rooms = list.rooms.slice(-1)
  const fake = fakeRooms({ list_rooms: () => created ? list : { ok: true, rooms: [] },
    create_room: () => { created = true; return fixture('03-create_room') } })
  const w = screen(fake); await flushPromises()
  expect(w.get('.empty-action .btn-primary').text()).toBe('New room')
  await newRoom(w, 'Porch')
  expect(w.text()).not.toContain('No rooms yet')
  await w.get('form').trigger('submit'); await flushPromises()
  expect(room(w, 'Porch').classes()).toContain('active')
})
it.each([
  [fixture('16-create_room_existing'), 'A room of this id exists already, here or in one of your networks. Choose another id.'],
  [{ ok: false, error: 'a shared computer holds no rooms of its own' }, 'This is a shared computer, which holds no rooms of its own.'],
  ['unreachable', "Radio isn't reachable, so the room wasn't opened."],
  [{ nope: 1 }, "Radio's answer couldn't be read; check the room list before trying again."],
])('keeps the new room fields after a failed create', async (answer, message) => {
  const w = screen(fakeRooms({ create_room: answer })); await newRoom(w)
  await w.get('form').trigger('submit'); await flushPromises()
  expect(w.get('.invalid-feedback').text()).toBe(message)
  expect(field(w, 'Title').element.value).toBe('Garden Party')
  expect(field(w, 'Room id').element.value).toBe('garden-party')
  await field(w, 'Title').setValue('Garden Party again')
  expect(w.find('.invalid-feedback').exists()).toBe(false)
})
it('disables opening an empty title or invalid id and guards form submission', async () => {
  const fake = fakeRooms(); const w = screen(fake); await newRoom(w, '')
  expect(button(w, 'Open room').attributes('disabled')).toBeDefined()
  await field(w, 'Room id').setValue('porch'); await field(w, 'Title').setValue('   ')
  expect(button(w, 'Open room').attributes('disabled')).toBeDefined()
  await w.get('form').trigger('submit')
  expect(fake.calls.filter(c => c.op === 'create_room')).toHaveLength(0)
  await field(w, 'Title').setValue('Garden Party'); await field(w, 'Room id').setValue('a b')
  expect(button(w, 'Open room').attributes('disabled')).toBeDefined()
  expect(w.get('form .form-hint').classes()).toContain('text-danger')
  await field(w, 'Title').trigger('keydown', { key: 'Enter' }); await w.get('form').trigger('submit')
  expect(fake.calls.filter(c => c.op === 'create_room')).toHaveLength(0)
})
it('keeps the new room inputs read only and prevents a duplicate create while sending', async () => {
  let finish!: (answer: Record<string, unknown>) => void
  const fake = fakeRooms({ create_room: () => new Promise(resolve => { finish = resolve }) })
  const w = screen(fake); await newRoom(w); await w.get('form').trigger('submit')
  expect(button(w, 'Open room').attributes('disabled')).toBeDefined()
  expect(button(w, 'Cancel').attributes('disabled')).toBeDefined()
  expect(field(w, 'Title').attributes('readonly')).toBeDefined()
  expect(field(w, 'Room id').attributes('readonly')).toBeDefined()
  await w.get('form').trigger('submit')
  expect(fake.calls.filter(c => c.op === 'create_room')).toHaveLength(1)
  finish(fixture('16-create_room_existing')); await flushPromises()
  expect(button(w, 'Cancel').attributes('disabled')).toBeUndefined()
  expect(field(w, 'Title').attributes('readonly')).toBeUndefined()
  await field(w, 'Room id').setValue('porch')
  expect(w.find('.invalid-feedback').exists()).toBe(false)
})
it('cancels the new room form without sending and starts fresh when reopened', async () => {
  const fake = fakeRooms(); const w = screen(fake); await newRoom(w)
  await button(w, 'Cancel').trigger('click')
  expect(w.find('form').exists()).toBe(false)
  expect(fake.calls.filter(c => c.op === 'create_room')).toHaveLength(0)
  await button(w, 'New room').trigger('click')
  expect(field(w, 'Title').element.value).toBe('')
  expect(field(w, 'Room id').element.value).toBe('')
})
it('keeps no id the person wrote, and no refusal, for the next form', async () => {
  const w = screen(fakeRooms({ create_room: fixture('16-create_room_existing') })); await newRoom(w, '')
  await field(w, 'Room id').setValue('porch')
  await button(w, 'Cancel').trigger('click')
  await newRoom(w)
  expect(field(w, 'Room id').element.value).toBe('garden-party')
  await w.get('form').trigger('submit'); await flushPromises()
  expect(w.find('.invalid-feedback').exists()).toBe(true)
  await button(w, 'Cancel').trigger('click'); await button(w, 'New room').trigger('click')
  expect(w.find('.invalid-feedback').exists()).toBe(false)
  await button(w, 'Cancel').trigger('click'); await button(w, 'New room').trigger('click')
  await field(w, 'Room id').setValue('porch')
  await button(w, 'Cancel').trigger('click'); await button(w, 'New room').trigger('click')
  expect(field(w, 'Room id').element.value).toBe('')
})
it('renders a new room refusal as text', async () => {
  const w = screen(fakeRooms({ create_room: { ok: false, error: '<b>x</b>' } })); await newRoom(w)
  await w.get('form').trigger('submit'); await flushPromises()
  expect(w.get('.invalid-feedback').text()).toBe('Radio refused it: <b>x</b>')
  expect(w.find('b').exists()).toBe(false)
})
it('does not call Radio after unmounting during a create', async () => {
  let finish!: (answer: Record<string, unknown>) => void
  const fake = fakeRooms({ create_room: () => new Promise(resolve => { finish = resolve }) })
  const w = screen(fake); await newRoom(w); await w.get('form').trigger('submit')
  w.unmount(); const count = fake.calls.length
  finish(fixture('03-create_room')); await flushPromises(); await vi.advanceTimersByTimeAsync(20000)
  expect(fake.calls).toHaveLength(count)
})
it('opens the created room after a failed list poll unmounts the form', async () => {
  let finish!: (answer: Record<string, unknown>) => void
  let reachable = true; let created = false
  const fake = fakeRooms({
    create_room: () => new Promise(resolve => { finish = resolve }),
    list_rooms: () => !reachable ? 'unreachable' : created ? createdList() : fixture('08-list_rooms'),
  })
  const w = screen(fake); await newRoom(w); await w.get('form').trigger('submit')
  reachable = false; await tick()
  expect(w.find('form').exists()).toBe(false)
  expect(w.get('.alert-warning').text()).toContain("Radio isn't running")
  reachable = true; created = true
  finish(fixture('03-create_room')); await flushPromises()
  expect(room(w, 'Garden Party').classes()).toContain('active')
  expect(w.find('form').exists()).toBe(false)
})
it('leaves a room pending when an older list includes it before the create finishes', async () => {
  let finish!: (answer: Record<string, unknown>) => void
  let lists = 0
  const fake = fakeRooms({ list_rooms: request => request?.networks ? createdList() : ++lists === 2
    ? new Promise(resolve => { finish = resolve }) : lists > 2 ? createdList() : fixture('08-list_rooms') })
  const w = screen(fake); await newRoom(w); await tick()
  await w.get('form').trigger('submit'); await flushPromises()
  finish(createdList()); await flushPromises()
  expect(room(w, 'Garden').classes()).toContain('active')
  await vi.advanceTimersByTimeAsync(0); await flushPromises()
  expect(room(w, 'Garden Party').classes()).toContain('active')
})
it('clears a missing new room after the first list started after creation', async () => {
  let visible = false
  const fake = fakeRooms({ list_rooms: () => visible ? createdList() : fixture('08-list_rooms') })
  const w = screen(fake); await newRoom(w); await w.get('form').trigger('submit'); await flushPromises()
  expect(room(w, 'Garden').classes()).toContain('active')
  visible = true; await tick()
  expect(room(w, 'Garden').classes()).toContain('active')
  expect(room(w, 'Garden Party').classes()).not.toContain('active')
})
it('tells a helper under the person name from the person in status lines and their messages', async () => {
  const message = fixture('09-read').messages[0]
  const helper = { kind: 'helper', name: 'sam' }
  const person = { kind: 'human', name: 'sam' }
  const w = screen(fakeRooms({
    read: { ok: true, messages: [
      { ...message, seq: 1, kind: 'status_set', author: helper, body: 'plan: Rest' },
      { ...message, seq: 2, kind: 'status_set', author: person, body: 'plan: Rest' },
      { ...message, seq: 3, kind: 'status_clear', author: person, body: 'plan' },
      { ...message, seq: 4, kind: 'status_clear', author: helper, body: 'plan' },
    ] },
    status: { ok: true, status: [
      { key: 'mood', line: 'Rest', set_by: helper, set_at: 1700000000 },
      { key: 'plan', line: 'Rest', set_by: person, set_at: 1700000000 },
    ] },
  })); await flushPromises()
  expect(w.findAll('.col-lg-8 .badge').map(badge => badge.text())).toEqual(['mood · Rest · sam · helper', 'plan · Rest · You'])
  expect(w.findAll('.chat-bubbles .text-center').map(line => line.text())).toEqual([
    'sam · helper set plan: Rest', 'You set plan: Rest', 'You cleared plan', 'sam · helper cleared plan',
  ])
  expect(room(w, 'Garden').text()).toContain('sam · helper cleared plan')
})
it('wraps a long status line so who set it is never cut off', async () => {
  const w = screen(fakeRooms({ status: { ok: true, status: [{ key: 'plan', line: 'Approved · You '.repeat(13), set_by: { kind: 'helper', name: 'sam' }, set_at: 1700000000 }] } }))
  await flushPromises()
  const badge = w.get('.col-lg-8 .badge')
  expect(badge.text().endsWith(' · sam · helper')).toBe(true)
  // The badge clips what does not fit on its one line unless its text may wrap, and a long word may break.
  expect(badge.classes()).toEqual(expect.arrayContaining(['text-wrap', 'text-break', 'text-start']))
})
