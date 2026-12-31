import { flushPromises, mount } from '@vue/test-utils'
import { afterEach, beforeEach, expect, it, vi } from 'vitest'
import RadioScreen from '../src/RadioScreen.vue'
import { radioTransport } from '../src/transport'
import { usePanel } from '../src/views/usePanel'
import { usePanelList } from '../src/views/usePanelList'
import { useRooms } from '../src/views/useRooms'
import { fixture, fixtureTransport } from './fake-transport'

const words = { deliberations: 'Panels', deliberation: 'Panel', thisComputer: 'this computer', person: 'sam' }
const id = (letter: string) => letter.repeat(64)
const [home, studio, makers, library] = ['a', 'b', 'c', 'd'].map(id) as [string, string, string, string]
const network = (at: string, name: string, scope: string, extra = {}) => ({ id: at, name, scope, state: 'member', work_together: false, ...extra })
const room = (name: string, network: string, scope: string, extra = {}) => ({ id: name, home: 'test-host', title: name, created: 1700000000, last_seq: 1, network, scope, ...extra })
const mounted: ReturnType<typeof mount>[] = []
beforeEach(() => { localStorage.clear(); vi.useFakeTimers() })
afterEach(() => { mounted.splice(0).forEach(w => w.unmount()); vi.useRealTimers() })

const base = fixture('09-read').messages[0]
const post = (seq: number, body: string, extra = {}) => ({ ...base, seq, kind: 'post', body, author: { kind: 'helper', name: 'fern' }, ...extra })
const mara = { fingerprint: 'b71e03d9b71e03d9', name: 'Mara' }

function radio(rooms: Record<string, any>[], messages: Record<string, Record<string, any>[]> = {}, overrides: Parameters<typeof fixtureTransport>[0] = {}) {
  const at = (request: Record<string, unknown> | undefined) => rooms.find(item => item.id === request?.room)
  const labels = (request: Record<string, unknown> | undefined) => request?.networks ? { room_network: at(request)?.network, room_scope: at(request)?.scope } : {}
  return fixtureTransport({
    network_list: { ok: true, shared: false, networks: [network(home, 'home', 'personal'), network(studio, 'studio', 'internal', { work_together: true }), network(makers, 'makers', 'external')] },
    list_rooms: request => ({ ok: true, rooms: request?.networks ? rooms : rooms.filter(item => item.network === 'local').map(({ network, scope, ...item }) => item) }),
    read: request => {
      const held = (messages[String(request?.room)] ?? []).filter(message => message.seq > Number(request?.since ?? 0))
      return { ok: true, messages: request?.limit === 1 ? held.slice(-1) : held, ...labels(request) }
    },
    status: request => ({ ok: true, status: [], ...labels(request) }),
    deliberation_state: fixture('52-deliberation_state_plain_room'),
    ...overrides,
  })
}
function screen(fake: ReturnType<typeof radio>, tab: 'rooms' | 'deliberations' = 'rooms') {
  const w = mount(RadioScreen, { props: { words, tab }, global: { provide: { [radioTransport.key as symbol]: fake } } })
  mounted.push(w)
  return w
}
/** Rooms with nothing drawn, since dozens of bubbles take seconds on a busy computer. */
function undrawn(fake: ReturnType<typeof radio>) {
  let rooms!: ReturnType<typeof useRooms>
  mounted.push(mount({ setup() { rooms = useRooms(fake, () => 'sam'); return () => null } }))
  return rooms
}
async function open(fake: ReturnType<typeof radio>, name: string) {
  const w = screen(fake); await flushPromises()
  await w.findAll('.list-group-item').find(item => item.text().includes(name))!.trigger('click'); await flushPromises()
  return w
}
async function tick() { await vi.advanceTimersByTimeAsync(5000); await flushPromises() }

it('groups the rooms by network, the most trusted first, and opens this computer’s own', async () => {
  const w = screen(radio([
    room('swap', makers, 'external', { created: 1800000000 }), room('queue', studio, 'internal'), room('handoff', home, 'personal'), room('garden', 'local', 'local'),
  ])); await flushPromises()
  expect(w.findAll('.list-group-header').map(header => header.text().replace(/\s+/g, ' '))).toEqual([
    'This computerOnly you, here', 'Your computersPersonal', 'studioInternalworks together', 'makersExternal',
  ])
  expect(w.findAll('.list-group-item').map(item => item.get('.fw-bold').text())).toEqual(['garden', 'handoff', 'queue', 'swap'])
  expect(w.get('.list-group-item.active').text()).toContain('garden')
  expect(w.get('.col-lg-8').text()).toContain('on this computer')
})
it('says a network was left, and that its rooms are read only', async () => {
  const rooms = [room('garden', 'local', 'local'), room('swap', makers, 'external'), room('queue', studio, 'internal')]
  const w = await open(radio(rooms, {}, { network_list: { ok: true, networks: [network(makers, 'makers', 'external', { state: 'left' }), network(studio, 'studio', 'internal', { state: 'removed' })] } }), 'swap')
  expect(w.findAll('.list-group-header')[2]!.text()).toContain('left')
  expect(w.get('.card-footer').text()).toBe('This computer left makers, so its rooms are read only here.')
  await w.findAll('.list-group-item').find(item => item.text().includes('queue'))!.trigger('click'); await flushPromises()
  expect(w.get('.card-footer').text()).toBe('This computer was removed from studio, so its rooms are read only here.')
})
it('warns above an external room only, and offers no way to post in a network’s room yet', async () => {
  const fake = radio([room('garden', 'local', 'local'), room('queue', studio, 'internal'), room('swap', makers, 'external'), room('gone', id('e'), 'unknown')])
  const w = await open(fake, 'swap')
  expect(w.get('.alert-warning').text()).toContain('What people write here comes from outside your trusted networks.')
  expect(w.get('.col-lg-8 .card-header').text().replace(/\s+/g, ' ')).toBe('swapExternal makers · relay only')
  expect(w.find('textarea').exists()).toBe(false)
  expect(w.get('.card-footer').text()).toBe("This screen can't post in a network's room yet.")
  await w.findAll('.list-group-item').find(item => item.text().includes('gone'))!.trigger('click'); await flushPromises()
  expect(w.find('.alert-warning').exists()).toBe(true)
  for (const name of ['queue', 'garden']) {
    await w.findAll('.list-group-item').find(item => item.text().includes(name))!.trigger('click'); await flushPromises()
    expect(w.find('.alert-warning').exists(), name).toBe(false)
  }
  expect(w.find('textarea').exists()).toBe(true)
})
it('shows whose computer each message came from, and never a name without its key', async () => {
  const w = await open(radio([room('garden', 'local', 'local'), room('swap', makers, 'external')], { swap: [
    post(1, 'Greens?', { author: { kind: 'person', name: 'mara' }, participant: mara }),
    post(2, 'Beans', { participant: { ...mara, fingerprint: '19ac77f219ac77f2', name: 'Lee', duplicate_name: true, same_fingerprint: true } }),
    post(3, 'Chard', { participant: { ...mara, name: 'Ines', vouched_by: id('f') } }),
    post(4, 'No name', { participant: { fingerprint: '4f2a91c04f2a91c0' } }),
    post(5, 'Mine', { author: { kind: 'human', name: 'sam' }, participant: mara }),
  ] }), 'swap')
  const titles = w.findAll('.chat-bubble').map(bubble => bubble.get('.chat-bubble-title').text().replace(/\s+/g, ' '))
  expect(titles[0]).toContain('mara · person')
  expect(titles[0]).toContain('from “Mara” b71e03d9b71e03d9unverified')
  expect(titles[1]).toContain('from “Lee” 19ac77f219ac77f2')
  expect(titles[1]).toContain('name used by another computer too')
  expect(titles[1]).toContain("another computer's key starts the same")
  expect(titles[2]).toContain('from “Ines” b71e03d9b71e03d9vouched for')
  expect(titles[2]).not.toContain('unverified')
  expect(titles[3]).toContain('from a computer with no name 4f2a91c04f2a91c0')
  expect(titles[3]).not.toContain('unverified')
  expect(titles[4]).toBe('YouNov 14')
  expect(titles[4]).not.toContain('b71e')
})
it('shows a hidden message as hidden, whatever kind it was, in the room and in the list', async () => {
  const hidden = { hidden: true, author: { kind: 'hidden', name: 'Hidden' }, body: 'A moderator hid this message.' }
  const w = await open(radio([room('garden', 'local', 'local'), room('swap', makers, 'external')], { swap: [post(1, '', hidden), post(2, '', { ...hidden, kind: 'status_set', participant: mara })] }), 'swap')
  expect(w.findAll('.chat-bubble')).toHaveLength(2)
  for (const bubble of w.findAll('.chat-bubble')) {
    expect(bubble.get('.chat-bubble-author').text()).toBe('Hidden')
    expect(bubble.get('.chat-bubble-body').text()).toBe('A moderator hid this message.')
    expect(bubble.text()).not.toContain('Mara')
  }
  expect(w.get('.list-group-item.active .text-secondary.small.text-truncate').text()).toBe('A moderator hid this message.')
  expect(w.find('.avatar-list .avatar').exists()).toBe(false)
})
it('takes a message away once a moderator hides it, and brings it back after an undo', async () => {
  const messages = { swap: Array.from({ length: 60 }, (_, i) => post(i + 1, `Reply ${i + 1}`, { participant: mara })) }
  const rooms = undrawn(radio([room('garden', 'local', 'local'), room('swap', makers, 'external', { last_seq: 60 })], messages)); await flushPromises()
  await rooms.select(`${makers}/swap`)
  const bodies = () => rooms.messages.value.map(message => message.body)
  expect(bodies()).toHaveLength(50)
  const said = messages.swap[58]!
  messages.swap[58] = { ...said, hidden: true, author: { kind: 'hidden', name: 'Hidden' }, body: 'A moderator hid this message.' }
  messages.swap.splice(57, 1)
  await tick()
  expect(bodies().slice(-3)).toEqual(['Reply 57', 'A moderator hid this message.', 'Reply 60'])
  expect(bodies()).toHaveLength(49)
  messages.swap[57] = said
  await tick()
  expect(bodies().slice(-3)).toEqual(['Reply 57', 'Reply 59', 'Reply 60'])
})
it('takes a hidden message out of the list too, within a minute', async () => {
  const messages = { swap: [post(1, 'Rude words', { participant: mara })] }
  const w = screen(radio([room('garden', 'local', 'local'), room('swap', makers, 'external')], messages)); await flushPromises()
  expect(w.text()).toContain('Rude words')
  messages.swap = [post(1, 'A moderator hid this message.', { hidden: true, author: { kind: 'hidden', name: 'Hidden' } })]
  for (let i = 0; i < 12; i++) await tick()
  expect(w.text()).not.toContain('Rude words')
})
it('shows what Radio notes about a message and about the room', async () => {
  const fake = radio([room('garden', 'local', 'local'), room('swap', makers, 'external')], {}, {
    read: { ok: true, room_network: makers, note: 'The room’s home may have sent people different secrets.', messages: [post(1, 'Hi', { participant: mara, note: 'A moderator hid another message under this number.' })] },
  })
  const w = await open(fake, 'swap')
  expect(w.get('.chat-bubble').text()).toContain('A moderator hid another message under this number.')
  expect(w.get('.col-lg-8 .card .alert').text()).toBe('The room’s home may have sent people different secrets.')
})
it('says which network each writer in a shared room is of', async () => {
  const w = await open(radio([room('garden', 'local', 'local'), room('swap', makers, 'external', { shared_with: library })], { swap: [
    post(1, 'One', { participant: { ...mara, network: library } }), post(2, 'Two', { participant: { ...mara, network: makers } }), post(3, 'Three', { participant: mara }),
  ] }, { network_list: { ok: true, networks: [network(makers, 'makers', 'external'), network(library, 'library', 'external')] } }), 'swap')
  expect(w.get('.list-group-item.active').text()).toContain('with library')
  const titles = w.findAll('.chat-bubble-title').map(title => title.text())
  expect(titles[0]).toContain('library'); expect(titles[1]).toContain('makers'); expect(titles[2]).toContain('network not known')
})
it('shows a status line of a network’s room with the key that set it', async () => {
  const line = { key: 'mood', line: 'Ready', set_by: { kind: 'helper', name: 'fern' }, set_at: 1700000000, participant: mara }
  const w = await open(radio([room('garden', 'local', 'local'), room('swap', makers, 'external')], { swap: [post(1, 'mood: Ready', { kind: 'status_set', participant: mara })] },
    { status: request => ({ ok: true, status: request?.networks ? [line] : [], ...(request?.networks ? { room_network: makers } : {}) }) }), 'swap')
  const shown = w.get('.col-lg-8 .card-body.border-bottom')
  expect(shown.get('.badge').text()).toBe('mood · Ready · fern · helper')
  expect(shown.text()).toContain('from “Mara” b71e03d9b71e03d9unverified')
  expect(w.get('.chat-bubbles .text-center').text()).toContain('b71e03d9b71e03d9')
})
it('counts nothing new once a room is read to its end, though Radio left some numbers out', async () => {
  localStorage.setItem('radio-ui.seen.v1', JSON.stringify({ garden: 1, [`${makers}/swap`]: 0 }))
  const w = screen(radio([room('garden', 'local', 'local'), room('swap', makers, 'external', { last_seq: 9 })], { swap: [post(6, 'Hi')] })); await flushPromises()
  const item = () => w.findAll('.list-group-item').find(item => item.text().includes('swap'))!
  expect(item().text()).toContain('9 new')
  await item().trigger('click'); await flushPromises()
  expect(item().text()).not.toContain('new')
})
it('says when the networks’ rooms can’t be read, and keeps the ones it had', async () => {
  let refused = false
  const rooms = [room('garden', 'local', 'local'), room('swap', makers, 'external')]
  const w = screen(radio(rooms, {}, { list_rooms: request => refused && request?.networks ? { ok: false, error: 'busy' } : { ok: true, rooms: request?.networks ? rooms : [rooms[0]!] } })); await flushPromises()
  expect(w.text()).not.toContain('busy')
  refused = true; await tick()
  expect(w.findAll('.list-group-item')).toHaveLength(2)
  expect(w.get('.col-lg-4').text()).toContain("Your networks' rooms can't be read now: busy")
})
it('forgets no seen number while the networks’ rooms can’t be read', async () => {
  localStorage.setItem('radio-ui.seen.v1', JSON.stringify({ garden: 1, [`${makers}/swap`]: 1 }))
  let refused = true
  const rooms = [room('garden', 'local', 'local'), room('swap', makers, 'external')]
  const w = screen(radio(rooms, {}, { list_rooms: request => refused && request?.networks ? { ok: false, error: 'busy' } : { ok: true, rooms: request?.networks ? rooms : [rooms[0]!] } })); await flushPromises()
  expect(w.findAll('.list-group-item')).toHaveLength(1)
  refused = false; await tick()
  expect(w.findAll('.list-group-item')).toHaveLength(2)
  expect(w.text()).not.toContain('new')
})
it('reads this computer’s rooms and the more trusted networks’ before a network that opened very many', async () => {
  const many = Array.from({ length: 498 }, (_, i) => room(`a${i}`, makers, 'external'))
  const fake = radio([...many, room('garden', 'local', 'local'), room('queue', studio, 'internal')])
  const rooms = undrawn(fake)
  await vi.waitFor(() => expect(rooms.openRoom.value?.id).toBe('garden'))
  const reads = fake.calls.filter(call => call.op === 'deliberation_state' || (call.op === 'read' && call.request?.limit === 1))
  expect(reads).toHaveLength(400)
  expect(reads.slice(0, 4).map(call => call.request?.room)).toEqual(['garden', 'garden', 'queue', 'queue'])
}, 30_000)
it('keeps two rooms of one id apart', async () => {
  const fake = radio([], {}, {
    list_rooms: request => ({ ok: true, rooms: request?.networks ? [room('garden', makers, 'external', { title: 'Theirs' })] : [room('garden', 'local', 'local', { title: 'Ours' })] }),
    read: request => ({ ok: true, messages: [post(1, request?.networks ? 'From them' : 'From us')], ...(request?.networks ? { room_network: makers } : {}) }),
    status: request => ({ ok: true, status: [], ...(request?.networks ? { room_network: makers } : {}) }),
  })
  const w = screen(fake); await flushPromises()
  await w.get('textarea').setValue('A draft')
  expect(w.get('.chat').text()).toContain('From us')
  expect(w.findAll('.list-group-item.active')).toHaveLength(1)
  await w.findAll('.list-group-item')[1]!.trigger('click'); await flushPromises()
  expect(w.get('.col-lg-8 .card-title').text()).toBe('Theirs')
  expect(w.get('.chat').text()).toContain('From them'); expect(w.get('.chat').text()).not.toContain('From us')
  expect(w.find('textarea').exists()).toBe(false)
})
it('warns above a room shared with a network trusted less than its own', async () => {
  const w = await open(radio([room('garden', 'local', 'local'), room('queue', studio, 'internal', { shared_with: library })], {}, {
    network_list: { ok: true, networks: [network(studio, 'studio', 'internal'), network(library, 'library', 'external')] },
  }), 'queue')
  expect(w.find('.alert-warning').exists()).toBe(true)
  expect(w.get('.col-lg-8 .card-header').text()).toContain('External studio · with library')
})
it('says when a network’s rooms are full here', async () => {
  const w = await open(radio([room('garden', 'local', 'local'), room('swap', makers, 'external')], {}, { network_list: { ok: true, networks: [network(makers, 'makers', 'external', { rooms_full: true })] } }), 'swap')
  expect(w.get('.col-lg-8 .card').text()).toContain('The rooms of makers take all the space they may on this computer, so new messages don’t arrive.')
})
it('does not call a quoted person the one at this computer in a room others write in', async () => {
  const brought = { network: studio, network_name: 'studio', scope: 'internal', room: 'queue', title: 'Queue', left_out: 0, assistants_may_read: false,
    messages: [{ seq: 1, author_host: 'x', author: { kind: 'human', name: 'sam' }, sent_at: 1700000000, body: 'Said' }] }
  const quoted = { kind: 'quote', author: { kind: 'human', name: 'sam' }, quote: brought }
  const w = await open(radio([room('garden', 'local', 'local'), room('handoff', home, 'personal')], { garden: [post(1, '', quoted)], handoff: [post(1, '', quoted)] }), 'garden')
  expect(w.get('blockquote footer').text()).toContain('person at this computer')
  await w.findAll('.list-group-item').find(item => item.text().includes('handoff'))!.trigger('click'); await flushPromises()
  expect(w.get('blockquote footer').text()).not.toContain('at this computer')
  expect(w.get('.chat-bubble-title').text()).toContain('from test-host')
})

const panelRoom = () => [room('garden', 'local', 'local'), room('council', makers, 'external')]
const panelAnswers = (state = fixture('47-deliberation_state')) => ({
  deliberation_state: (request: Record<string, unknown> | undefined) => request?.room === 'council' ? request.networks ? { ...state, room_network: makers } : { ok: false, error: 'no such room' } : fixture('52-deliberation_state_plain_room'),
  deliberation_result: { ok: false, error: 'no round has finished yet' },
})
it('opens a network’s deliberation from its room, with its network and no way to interject', async () => {
  const state = fixture('47-deliberation_state'); state.deliberation.turns = [{ round: 1, seqs: [1] }]
  const w = await open(radio(panelRoom(), { council: [
    post(1, 'Oaks.\n```deliberation\nposition: propose\nitems: ["oak"]\n```', { participant: mara }),
    post(2, 'What about elms?', { author: { kind: 'person', name: 'lee' }, participant: { ...mara, name: 'Lee' } }),
    post(3, 'A moderator hid this message.', { hidden: true, author: { kind: 'hidden', name: 'Hidden' } }),
  ] }, panelAnswers(state)), 'council')
  expect(w.get('.radio-view').attributes('data-tab')).toBe('deliberations')
  expect(w.find('.alert-warning').exists()).toBe(true)
  expect(w.get('.col-lg-8 .card-header').text()).toContain('makers')
  const cards = w.findAll('.card-sm').map(card => card.text().replace(/\s+/g, ' '))
  expect(cards[0]).toContain('from “Mara” b71e03d9b71e03d9')
  expect(cards[1]).toContain('lee · person'); expect(cards[1]).toContain('interjected'); expect(cards[1]).toContain('from “Lee”')
  expect(w.get('.text-center').text()).toBe('A moderator hid this message.')
  expect(w.find('textarea').exists()).toBe(false)
  expect(w.get('.card-footer').text()).toBe("This screen can't post in a network's room yet.")
})
it('lists a network’s deliberations with their network', async () => {
  const w = screen(radio(panelRoom(), {}, panelAnswers()), 'deliberations'); await flushPromises()
  expect(w.get('.list-group-item').text()).toContain('makers')
  expect(w.get('.list-group-item').text()).toContain('External')
})
it('titles a network’s deliberation from its own room, not from another network’s of the same id', async () => {
  const rooms = [room('garden', 'local', 'local'), room('council', studio, 'internal', { title: 'Not this' }), room('council', makers, 'external', { title: 'Theirs' })]
  const state = { ...fixture('47-deliberation_state'), room_network: makers }
  let panel!: ReturnType<typeof usePanel>
  mounted.push(mount({ setup() { panel = usePanel(radio(rooms, {}, { ...panelAnswers(), deliberation_state: state, read: { ok: true, messages: [], room_network: makers, room_scope: 'external' } }), 'council', () => 'sam', makers); return () => null } })); await flushPromises()
  expect(panel.title.value).toBe('Theirs')
  expect(panel.place.value).toMatchObject({ network: makers, scope: 'external' })
})
it('says so where Radio gives no key for a status line, an event or a message', async () => {
  const line = { key: 'mood', line: 'Ready · “Ada” 0123456789abcdef', set_by: { kind: 'person', name: 'sam' }, set_at: 1700000000 }
  const w = await open(radio([room('garden', 'local', 'local'), room('swap', makers, 'external')], { swap: [post(1, 'mood: Ready', { kind: 'status_set' }), post(2, 'Hi')] },
    { status: request => ({ ok: true, status: request?.networks ? [line] : [], ...(request?.networks ? { room_network: makers } : {}) }) }), 'swap')
  expect(w.get('.col-lg-8 .card-body.border-bottom').text()).toMatch(/from a computer Radio doesn't name\s*unverified$/)
  expect(w.get('.col-lg-8 .card-body.border-bottom bdi').text()).toBe('mood · Ready · “Ada” 0123456789abcdef')
  expect(w.get('.chat-bubbles .text-center').text()).toContain('from a computer that calls itself “test-host”')
  expect(w.get('.chat-bubble-title').text()).toContain('from a computer that calls itself “test-host”')
  expect(w.findAll('.chat-bubbles .badge').map(badge => badge.text())).toEqual(['unverified', 'unverified'])
})
it('comes round to every preview where a network has very many open deliberations', async () => {
  const many = Array.from({ length: 450 }, (_, i) => room(`a${i}`, makers, 'external'))
  const messages = { swap: [post(1, 'Rude words')] }
  // An open one is read at every poll.
  const open = { ...fixture('47-deliberation_state'), room_network: makers }
  const rooms = undrawn(radio([...many, room('swap', library, 'external')], messages, {
    deliberation_state: request => request?.room === 'swap' ? { ok: false, error: 'not a deliberation' } : open,
  })); await flushPromises()
  const preview = () => rooms.listed.value.find(item => item.id === 'swap')?.preview
  for (let i = 0; i < 3; i++) await tick()
  expect(preview()).toContain('Rude words')
  messages.swap = [post(1, 'A moderator hid this message.', { hidden: true, author: { kind: 'hidden', name: 'Hidden' } })]
  for (let i = 0; i < 16; i++) await tick()
  expect(preview()).toBe('A moderator hid this message.')
}, 30_000)
it('says when a network has more rooms than the list takes, and forgets none it had seen', async () => {
  localStorage.setItem('radio-ui.seen.v1', JSON.stringify({ garden: 1, [`${makers}/z`]: 1 }))
  const rooms = undrawn(radio([room('garden', 'local', 'local'), ...Array.from({ length: 499 }, (_, i) => room(`a${i}`, makers, 'external', { last_seq: 0 }))], {}, {
    list_rooms: request => {
      if (!request?.networks) return { ok: true, rooms: [room('garden', 'local', 'local')] }
      const page = Array.from({ length: 500 }, (_, i) => room(`a${i}`, makers, 'external', { last_seq: 0 }))
      return { ok: true, rooms: request.after ? [room('b', makers, 'external', { last_seq: 0 }), room('queue', studio, 'internal')] : page }
    },
  }))
  await vi.waitFor(() => expect(rooms.openRoom.value?.id).toBe('garden'))
  expect(rooms.more.value).toBe(true)
  expect(rooms.listed.value.map(item => item.id)).toContain('queue')
  expect(rooms.listed.value.filter(item => item.network === makers)).toHaveLength(500)
  expect(JSON.parse(localStorage.getItem('radio-ui.seen.v1')!)).toHaveProperty([`${makers}/z`], 1)
}, 30_000)
it('takes a deliberation’s result away once a moderator hides a turn of it', async () => {
  const state = { ...fixture('47-deliberation_state'), room_network: makers }
  state.deliberation.round = 1; state.deliberation.outcome = 'agreed'
  let hidden = false
  const answer = { ...fixture('50-deliberation_result'), room_network: makers }
  const w = await open(radio(panelRoom(), {}, { ...panelAnswers(state), read: { ok: true, messages: [], room_network: makers, room_scope: 'external' },
    deliberation_result: () => hidden ? { ok: false, error: 'a moderator hid a turn of this deliberation' } : answer }), 'council')
  expect(w.find('.col-lg-4 .btn').text()).toBe('Copy as text')
  hidden = true; await tick()
  expect(w.find('.col-lg-4 .btn').exists()).toBe(false)
  expect(w.get('.col-lg-4').text()).toContain("The result can't be shown.")
  expect(w.get('.alert-danger').text()).toBe('a moderator hid a turn of this deliberation')
})
it('warns above an open deliberation as soon as its network is marked external', async () => {
  let scope = 'internal'
  const state = { ...fixture('47-deliberation_state'), room_network: makers }
  const w = await open(radio(panelRoom(), {}, { ...panelAnswers(state), read: () => ({ ok: true, messages: [], room_network: makers, room_scope: scope }) }), 'council')
  expect(w.find('.alert-warning').exists()).toBe(false)
  scope = 'external'; await tick()
  expect(w.find('.alert-warning').exists()).toBe(true)
})
/** More pages than the screen reads, all but one room of them this computer's own, so little is drawn. */
const crowded = (request: Record<string, unknown> | undefined) => ({ ok: true, rooms: !request?.networks ? [room('garden', 'local', 'local')]
  : [...request.after ? [] : [room('council', makers, 'external')], ...Array.from({ length: 500 }, (_, i) => room(`l${i}`, 'local', 'local'))].slice(0, 500) })
it('tells the person that rooms are left out, on each tab and also where nothing is listed', async () => {
  const rooms = screen(radio(panelRoom(), {}, { list_rooms: crowded })); await vi.waitFor(() => expect(rooms.get('[role=status]').text()).toContain('more rooms than this list takes'))
  const left = 'A network has more rooms than this screen lists, so some panels may be left out.'
  const none = screen(radio(panelRoom(), {}, { list_rooms: crowded }), 'deliberations'); await vi.waitFor(() => expect(none.text()).toContain('No panels yet'))
  expect(none.get('[role=status]').text()).toBe(left)
  const some = screen(radio(panelRoom(), {}, { ...panelAnswers(), list_rooms: crowded }), 'deliberations'); await vi.waitFor(() => expect(some.find('.list-group-item').exists()).toBe(true))
  expect(some.get('[role=status]').text()).toBe(left)
}, 30_000)
it('reads no further page once it has a deliberation’s room', async () => {
  const pages: unknown[] = []
  const list_rooms = (request: Record<string, unknown> | undefined) => { if (request?.networks) pages.push(request.after); return crowded(request) }
  const state = { ...fixture('47-deliberation_state'), room_network: makers }
  let panel!: ReturnType<typeof usePanel>
  mounted.push(mount({ setup() { panel = usePanel(radio(panelRoom(), {}, { ...panelAnswers(state), list_rooms }), 'council', () => 'sam', makers); return () => null } })); await flushPromises()
  expect(panel.panel.value).not.toBeNull()
  expect(pages).toEqual([undefined])
})
it('warns above an open deliberation as soon as its room is shared with an external network', async () => {
  let more = {}
  const w = await open(radio([room('garden', 'local', 'local'), room('council', studio, 'internal')], {}, { ...panelAnswers(),
    network_list: { ok: true, networks: [network(studio, 'studio', 'internal'), network(library, 'library', 'external')] },
    deliberation_state: request => request?.networks ? { ...fixture('47-deliberation_state'), room_network: studio } : { ok: false, error: 'no such room' },
    read: () => ({ ok: true, messages: [], room_network: studio, room_scope: 'internal', ...more }) }), 'council')
  expect(w.find('.alert-warning').exists()).toBe(false)
  more = { room_shared_with: library }; await tick()
  expect(w.find('.alert-warning').exists()).toBe(true)
})
it('comes round to every network’s deliberations where one has very many open', async () => {
  const open = fixture('47-deliberation_state')
  const many = Array.from({ length: 450 }, (_, i) => room(`a${i}`, makers, 'external'))
  let list!: ReturnType<typeof usePanelList>
  mounted.push(mount({ setup() { list = usePanelList(radio([...many, room('council', library, 'external')], {}, {
    deliberation_state: request => ({ ...open, room_network: request?.room === 'council' ? library : makers }) })); return () => null } })); await flushPromises()
  for (let i = 0; i < 3; i++) await tick()
  expect(list.listed.value.map(item => item.id)).toContain('council')
}, 30_000)
it('sets Radio’s note about an event on a line of its own', async () => {
  const w = await open(radio([room('garden', 'local', 'local'), room('swap', makers, 'external')], { swap: [post(1, 'mood: ok', { kind: 'status_set', author: { kind: 'human', name: 'sam' }, note: 'Different messages.' })] }), 'swap')
  expect(w.get('.chat-bubbles .text-center > div:last-child').text()).toBe('Different messages.')
})
