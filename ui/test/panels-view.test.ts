import { mount, flushPromises } from '@vue/test-utils'
import { afterEach, beforeEach, expect, it, vi } from 'vitest'
import RadioScreen from '../src/RadioScreen.vue'
import { radioTransport, type RadioTransport } from '../src/transport'
import { usePanel } from '../src/views/usePanel'
import { fixture, fixtureTransport } from './fake-transport'
const words = { deliberations: 'Panels', deliberation: 'Panel', thisComputer: 'this computer', person: 'sam' }
const mounted: ReturnType<typeof mount>[] = []
beforeEach(() => { localStorage.clear(); vi.useFakeTimers() })
afterEach(() => { mounted.splice(0).forEach(w => w.unmount()); vi.useRealTimers(); vi.unstubAllGlobals() })
function rooms() { const r = fixture('08-list_rooms'); r.rooms = [{ ...r.rooms[0], id: 'council', title: 'Council' }, r.rooms[0]]; return r }
function state(extra = {}) { const s = fixture('47-deliberation_state'); Object.assign(s.deliberation, { time_box: '1h', turns: [{ round: 1, seqs: [1] }] }, extra); return s }
function messages() {
  const r = fixture('09-read'); r.messages = [ { ...r.messages[0], seq: 1, body: 'I would plant first.\n```deliberation\nposition: propose\nitems: ["oak", "elm"]\nobjections: "too shady"\n```' }, { ...r.messages[0], seq: 2, author: { kind: 'human', name: 'sam' }, body: 'Plant trees' } ]; return r
}
function fakePanels(overrides: Parameters<typeof fixtureTransport>[0] = {}) {
  return fixtureTransport({ list_rooms: rooms(), deliberation_state: r => r?.room === 'garden' ? fixture('52-deliberation_state_plain_room') : state(), read: r => r?.since ? { ok: true, messages: [] } : messages(), deliberation_result: fixture('48-deliberation_result_no_round'), ...overrides })
}
function screen(fake = fakePanels(), tab = 'deliberations') {
  const w = mount(RadioScreen, { props: { words, tab: tab as 'deliberations' | 'rooms' }, global: { provide: { [radioTransport.key as symbol]: fake } } }); mounted.push(w); return w
}
/** One panel with nothing drawn, since hundreds of turns take seconds on a busy computer. */
function undrawnPanel(fake: RadioTransport) {
  let panel!: ReturnType<typeof usePanel>
  mounted.push(mount({ setup() { panel = usePanel(fake, 'council', () => 'sam'); return () => null } }))
  return panel
}
function button(w: ReturnType<typeof screen>, text: string) { return w.findAll('button').find(b => b.text() === text)! }
async function open(fake = fakePanels()) { const w = screen(fake); await flushPromises(); await w.get('.list-group-item').trigger('click'); await flushPromises(); return w }
async function tick() { await vi.advanceTimersByTimeAsync(5000); await flushPromises() }
it('lists only panels remembers plain rooms and goes back from a panel', async () => {
  const fake = fakePanels(); const w = screen(fake); await flushPromises()
  expect(w.findAll('.list-group-item')).toHaveLength(1)
  expect(w.get('.list-group-item').text()).toContain('Council')
  expect(w.text()).toContain('Round 1 · 1 of 2 has posted'); expect(w.text()).toContain('in progress')
  await tick(); expect(fake.calls.filter(c => c.op === 'deliberation_state' && c.request?.room === 'garden')).toHaveLength(1)
  await w.get('.list-group-item').trigger('click'); await flushPromises()
  expect(w.find('#radio-interject').exists()).toBe(true)
  await button(w, 'All Panels').trigger('click'); await flushPromises()
  expect(w.find('#radio-interject').exists()).toBe(false); expect(w.text()).toContain('Council')
})
it('routes a panel from Rooms and leaves plain rooms in Rooms', async () => {
  const w = screen(fakePanels(), 'rooms'); await flushPromises()
  await w.findAll('.list-group-item').find(b => b.text().includes('Garden'))!.trigger('click'); await flushPromises()
  expect(w.get('.radio-view').attributes('data-tab')).toBe('rooms')
  await w.findAll('.list-group-item').find(b => b.text().includes('Council'))!.trigger('click'); await flushPromises()
  expect(w.get('.radio-view').attributes('data-tab')).toBe('deliberations')
  expect(w.emitted('update:tab')?.at(-1)).toEqual(['deliberations'])
  expect(w.text()).toContain('All Panels')
})
it('shows live turns interjections seats and the unfinished result', async () => {
  const w = await open()
  for (const text of ['Council', 'Panel · a list of 2 · started', 'Round 1 · in progress', 'I would plant first.', 'Objection: too shady', 'interjected', 'It is not a vote.', '1 of 2 posted', 'juniper', 'fern', 'thinking', 'Time box 1 hour', 'So far', 'No round has finished yet.']) expect(w.text()).toContain(text)
  expect(w.get('ol').text()).toBe('oakelm'); expect(w.get('.card-actions .status').text()).toBe('Round 1')
})
it('shows an agreed result and copies its markdown on a click', async () => {
  const writeText = vi.fn().mockResolvedValue(undefined); Object.defineProperty(navigator, 'clipboard', { configurable: true, value: { writeText } })
  const result = fixture('50-deliberation_result')
  const w = await open(fakePanels({ deliberation_state: fixture('49-deliberation_turn_steps'), deliberation_result: result }))
  expect(w.text()).toContain('All 2 seats agreed in round 1.'); expect(w.get('.card-actions .badge').text()).toBe('Agreed')
  expect(w.find('textarea').exists()).toBe(false); expect(w.text()).not.toContain('thinking'); expect(w.find('.list-group .badge').exists()).toBe(false)
  expect(writeText).not.toHaveBeenCalled(); await button(w, 'Copy as text').trigger('click'); await flushPromises()
  expect(writeText).toHaveBeenCalledWith(result.markdown); expect(w.text()).toContain('Copied')
  await vi.advanceTimersByTimeAsync(2000); expect(w.text()).toContain('Copy as text')
})
it('shows deadlock dissent and the largest group proposal', async () => {
  const result = fixture('50-deliberation_result'); result.result.outcome = 'deadlock'; result.result.groups.push({ members: ['fern'], weight: 0, answer: ['ash'] }); result.result.dissent = [{ member: 'fern', holdout: true, objections: 'too shady' }]
  const w = await open(fakePanels({ deliberation_state: state({ outcome: 'deadlock', round: 1 }), deliberation_result: result }))
  for (const text of ['No agreement', 'largest group', 'oak', 'Dissent', 'fern (holdout): too shady']) expect(w.text()).toContain(text)
})
it('shows expired panels without an interjection form', async () => {
  const w = await open(fakePanels({ deliberation_state: state({ expired: true }), deliberation_result: fixture('50-deliberation_result') }))
  expect(w.get('.card-actions .badge').text()).toBe("Time's up"); expect(w.get('.col-lg-4 .card-body').text()).toContain("Time's up"); expect(w.find('textarea').exists()).toBe(false)
})
it('polls since the newest message and results only when state changes and stops on unmount', async () => {
  const answer = state(); const fake = fakePanels({ deliberation_state: answer }); const w = await open(fake)
  await tick(); expect(fake.calls.filter(c => c.op === 'read').at(-1)?.request).toEqual({ room: 'council', reader: { kind: 'human', name: 'sam' }, since: 2 })
  expect(fake.calls.filter(c => c.op === 'deliberation_result')).toHaveLength(1)
  answer.deliberation.round = 1; await tick(); expect(fake.calls.filter(c => c.op === 'deliberation_result')).toHaveLength(2)
  const count = fake.calls.length; w.unmount(); await vi.advanceTimersByTimeAsync(20000); expect(fake.calls).toHaveLength(count)
})
it('interjects as a plain human post and immediately reads again', async () => {
  const fake = fakePanels(); const w = await open(fake); const count = fake.calls.filter(c => c.op === 'read').length
  await w.get('textarea').setValue('Plant oak'); await button(w, 'Interject').trigger('click'); await flushPromises()
  expect(fake.calls.find(c => c.op === 'post')?.request).toEqual({ room: 'council', author: { kind: 'human', name: 'sam' }, body: 'Plant oak' })
  expect(fake.calls.some(c => c.op === 'deliberation_turn')).toBe(false); expect((w.get('textarea').element as HTMLTextAreaElement).value).toBe('')
  expect(fake.calls.filter(c => c.op === 'read').length).toBeGreaterThan(count)
})
it.each([['refused', fixture('12-post_refused'), 'Radio refused it: not a member'], ['unreachable', 'unreachable', "Radio isn't reachable, so nothing was sent."]])('keeps an interjection after a %s post', async (_kind, answer, error) => {
  const w = await open(fakePanels({ post: answer as any })); await w.get('textarea').setValue('Plant oak'); await w.get('textarea').trigger('keydown', { key: 'Enter', ctrlKey: true }); await flushPromises()
  expect(w.get('.invalid-feedback').text()).toBe(error); expect((w.get('textarea').element as HTMLTextAreaElement).value).toBe('Plant oak')
  await w.get('textarea').setValue('x'.repeat(4097)); expect(button(w, 'Interject').attributes('disabled')).toBeDefined(); expect(w.text()).toContain('A message can be at most 4 KB.'); expect(w.find('.invalid-feedback').exists()).toBe(false)
})
it('shows list errors and the log tab and an empty list', async () => {
  const w = screen(fakePanels({ list_rooms: 'unreachable' })); await flushPromises()
  expect(w.text()).toContain("Radio isn't running"); expect(w.text()).toContain('Panels are saved, but no seat can take a turn until Radio starts again.')
  await button(w, 'See the log').trigger('click'); expect(w.get('.radio-view').attributes('data-tab')).toBe('status')
  const empty = screen(fakePanels({ deliberation_state: fixture('52-deliberation_state_plain_room') })); await flushPromises(); expect(empty.text()).toContain('No panels yet')
})
it('shows a missing panel error and clears a read error on the next good cycle', async () => {
  let failed = false; const fake = fakePanels({ read: () => failed ? { ok: false, error: 'read failed' } : messages() }); const w = await open(fake)
  failed = true; await tick(); expect(w.get('.alert-danger').text()).toBe('read failed'); expect(w.text()).toContain('oak')
  failed = false; await tick(); expect(w.find('.alert-danger').exists()).toBe(false)
  fake.call = async op => op === 'deliberation_state' ? { ok: false, error: 'no such room' } : { ok: true }
  await tick(); expect(w.text()).toContain("This panel can't be shown")
})
it('renders remote strings as text', async () => {
  const list = rooms(); list.rooms[0].title = '<i>y</i>'; const read = messages(); read.messages[0].body = '```deliberation\nposition: propose\nitems: ["<b>x</b>"]\nobjections: "<u>z</u>"\n```'
  const w = await open(fakePanels({ list_rooms: list, read })); expect(w.text()).toContain('<b>x</b>'); expect(w.text()).toContain('<i>y</i>'); expect(w.text()).toContain('<u>z</u>'); expect(w.find('b, i, u').exists()).toBe(false)
})
it('waits for a pending page cycle before polling again', async () => {
  let finish!: (answer: Record<string, unknown>) => void
  let pending = false
  const fake = fakePanels({ read: () => pending ? new Promise(resolve => { finish = resolve }) : messages() })
  const w = await open(fake); pending = true; await tick()
  const count = fake.calls.length; await vi.advanceTimersByTimeAsync(20000); expect(fake.calls).toHaveLength(count)
  finish(messages()); await flushPromises(); pending = false
  await vi.advanceTimersByTimeAsync(4999); expect(fake.calls).toHaveLength(count)
  await vi.advanceTimersByTimeAsync(1); await flushPromises(); expect(fake.calls.length).toBeGreaterThan(count)
  expect(w.text()).toContain('Council')
})
it('refreshes the result when outcome or expiry changes and retries a failed result', async () => {
  const answer = state(); let fail = false
  const fake = fakePanels({ deliberation_state: answer, deliberation_result: () => fail ? { ok: false, error: 'result failed' } : fixture('50-deliberation_result') })
  const w = await open(fake)
  fail = true; answer.deliberation.outcome = 'agreed'; await tick()
  expect(w.get('.alert-danger').text()).toBe('result failed'); expect(w.text()).toContain('All 2 seats agreed')
  fail = false; await tick(); expect(w.find('.alert-danger').exists()).toBe(false)
  answer.deliberation.expired = true; await tick()
  expect(fake.calls.filter(c => c.op === 'deliberation_result')).toHaveLength(4)
})
it('reads a known title only once and preserves the room id when missing', async () => {
  const fake = fakePanels(); await open(fake); const count = fake.calls.filter(c => c.op === 'list_rooms').length
  await tick(); expect(fake.calls.filter(c => c.op === 'list_rooms')).toHaveLength(count)
  let missing = false; const list = rooms()
  const other = fakePanels({ list_rooms: () => missing ? { ok: true, rooms: [] } : list })
  const w = screen(other); await flushPromises(); missing = true; await w.get('.list-group-item').trigger('click'); await flushPromises()
  expect(w.get('.col-lg-8 .card-title').text()).toBe('council'); expect(w.get('.col-lg-8 .card-header').text()).not.toContain('started')
  missing = false; await tick(); expect(w.get('.col-lg-8 .card-title').text()).toBe('Council')
})
it('shows loading refused and unreadable list states and the optional start action', async () => {
  let finish!: (answer: Record<string, unknown>) => void
  const w = screen(fakePanels({ list_rooms: () => new Promise(resolve => { finish = resolve }) }))
  expect(w.text()).toContain('Loading panels…'); finish({ ok: false, error: 'not allowed' }); await flushPromises()
  expect(w.get('.alert-danger').text()).toContain("Panels can't be shown"); expect(w.text()).toContain('not allowed')
  const unreadable = screen(fakePanels({ list_rooms: { ok: true, rooms: 'wrong' } })); await flushPromises(); expect(unreadable.text()).toContain('Radio sent an answer this screen cannot read')
  const start = vi.fn(); const fake = fakePanels({ list_rooms: 'unreachable' })
  const started = mount(RadioScreen, { props: { words, tab: 'deliberations', onStartRadio: start }, global: { provide: { [radioTransport.key as symbol]: fake } } }); mounted.push(started)
  await flushPromises(); await button(started, 'Start Radio').trigger('click'); expect(start).toHaveBeenCalledOnce()
})
it('replaces an unreachable panel with the shared alert and restores it next cycle', async () => {
  let unreachable = false
  const fake = fakePanels({ deliberation_state: () => unreachable ? 'unreachable' : state() }); const w = await open(fake)
  unreachable = true; await tick(); expect(w.text()).toContain("Radio isn't running"); expect(w.find('textarea').exists()).toBe(false)
  unreachable = false; await tick(); expect(w.find('textarea').exists()).toBe(true)
})
it('reports clipboard failure for two seconds', async () => {
  Object.defineProperty(navigator, 'clipboard', { configurable: true, value: undefined })
  const w = await open(fakePanels({ deliberation_state: fixture('49-deliberation_turn_steps'), deliberation_result: fixture('50-deliberation_result') }))
  await button(w, 'Copy as text').trigger('click'); await flushPromises(); expect(w.text()).toContain('Copy failed')
  await vi.advanceTimersByTimeAsync(2000); expect(w.text()).toContain('Copy as text')
})
it('limits panel discovery to four calls and retries unknown rooms', async () => {
  const list = rooms(); list.rooms = Array.from({ length: 6 }, (_, index) => ({ ...list.rooms[0], id: `council-${index}`, title: `Council ${index}` }))
  const finishes: ((answer: Record<string, unknown>) => void)[] = []
  const fake = fakePanels({ list_rooms: list, deliberation_state: () => new Promise(resolve => { finishes.push(resolve) }) })
  const w = screen(fake); await flushPromises(); expect(finishes).toHaveLength(4)
  finishes.splice(0).forEach(finish => finish({ ok: false, error: 'try again' })); await flushPromises(); expect(finishes).toHaveLength(2)
  finishes.splice(0).forEach(finish => finish(state())); await flushPromises(); expect(w.findAll('.list-group-item')).toHaveLength(2)
  await tick(); expect(finishes).toHaveLength(4)
  w.unmount(); finishes.splice(0).forEach(finish => finish(state())); await flushPromises()
  const count = fake.calls.length; await vi.advanceTimersByTimeAsync(20000); expect(fake.calls).toHaveLength(count)
})
it('catches up at most ten pages and keeps only the newest five hundred messages', async () => {
  const base = messages().messages[1]; let seq = 2
  const fake = fakePanels({ read: r => {
    if (!r?.since) return messages()
    // Stop an unbounded implementation so the assertion can report the extra request.
    if (seq > 5002) throw new Error('Too many reads')
    return { ok: true, messages: Array.from({ length: 500 }, () => ({ ...base, seq: ++seq, body: `Post ${seq}` })) }
  } })
  const panel = undrawnPanel(fake); await flushPromises(); await tick()
  expect(fake.calls.filter(c => c.op === 'read')).toHaveLength(11)
  expect(fake.calls.filter(c => c.op === 'read').at(-1)?.request?.since).toBe(4502)
  expect(panel.messages.value).toHaveLength(500)
  expect(panel.messages.value[0]!.body).toBe('Post 4503'); expect(panel.messages.value.at(-1)!.body).toBe('Post 5002')
})
it('keeps the pages before a short last page', async () => {
  const base = messages().messages[1]
  const fake = fakePanels({ read: r => {
    if (!r?.since) return messages()
    if (r.since === 502) return { ok: true, messages: [{ ...base, seq: 503, body: 'Last post' }] }
    return { ok: true, messages: Array.from({ length: 500 }, (_, i) => ({ ...base, seq: i + 3, body: `Post ${i + 3}` })) }
  } })
  const panel = undrawnPanel(fake); await flushPromises(); await tick()
  expect(panel.messages.value).toHaveLength(500)
  expect(panel.messages.value[0]!.body).toBe('Post 4'); expect(panel.messages.value.at(-1)!.body).toBe('Last post')
})
it('shows an interjection read before the first turn', async () => {
  const read = messages(); read.messages = []
  const fake = fakePanels({ deliberation_state: state({ round: 0, posted: [] }), read: () => read, post: () => {
    read.messages = [messages().messages[1]]
    return fixture('04-post')
  } })
  const w = await open(fake)
  await w.get('textarea').setValue('Plant trees'); await button(w, 'Interject').trigger('click'); await flushPromises()
  expect(w.get('.border-warning').text()).toContain('Plant trees')
  expect(w.get('.border-warning .badge').text()).toBe('interjected')
})
it.each(['agreed', 'deadlock'])('gives the ended outcome priority over expiry for %s', async outcome => {
  const result = fixture('50-deliberation_result'); result.result.outcome = outcome
  const w = await open(fakePanels({ deliberation_state: state({ outcome, round: 1, expired: true }), deliberation_result: result }))
  expect(w.get('.card-actions .badge').text()).toBe(outcome === 'agreed' ? 'Agreed' : 'No agreement')
  expect(w.get('.col-lg-4 .card-status-top').classes()).toContain(outcome === 'agreed' ? 'bg-green' : 'bg-orange')
  expect(w.text()).toContain(outcome === 'agreed' ? 'All 2 seats agreed in round 1.' : 'The seats stopped moving closer after round 1.')
  expect(w.text()).not.toContain("Time's up")
})
it.each([false, true])('shows an unfamiliar outcome without an ending sentence when expiry is %s', async expired => {
  const result = fixture('50-deliberation_result'); result.result.outcome = 'paused'
  const w = await open(fakePanels({ deliberation_state: state({ outcome: 'paused', round: 1, expired }), deliberation_result: result }))
  expect(w.get('.col-lg-4 .card-status-top').classes()).toContain('bg-secondary')
  expect(w.findAll('.col-lg-4 .card-title').at(-1)!.text()).toBe('paused')
  expect(w.text()).not.toContain('The seats stopped moving closer')
  expect(w.text()).not.toContain('The time box ran out')
})
it('asks a closed panel again only after new messages arrive', async () => {
  const list = rooms(); const fake = fakePanels({ list_rooms: list, deliberation_state: state({ outcome: 'agreed', round: 1 }) })
  screen(fake); await flushPromises(); await tick(); await tick()
  expect(fake.calls.filter(c => c.op === 'deliberation_state' && c.request?.room === 'council')).toHaveLength(1)
  list.rooms[0].last_seq++; await tick()
  expect(fake.calls.filter(c => c.op === 'deliberation_state' && c.request?.room === 'council')).toHaveLength(2)
})
it('gives up looking for a missing title after three tries', async () => {
  let missing = false
  const fake = fakePanels({ list_rooms: () => missing ? { ok: true, rooms: [] } : rooms() })
  const w = screen(fake); await flushPromises(); missing = true
  const before = fake.calls.filter(c => c.op === 'list_rooms').length
  await w.get('.list-group-item').trigger('click'); await flushPromises()
  for (let cycle = 1; cycle < 5; cycle++) await tick()
  expect(fake.calls.filter(c => c.op === 'list_rooms')).toHaveLength(before + 3)
  expect(w.get('.col-lg-8 .card-title').text()).toBe('council')
})
it('keeps the message array when an empty catch up arrives', async () => {
  const w = await open(); const page = w.findComponent({ name: 'Deliberation' })
  const initial = (page.vm as any).$.setupState.messages
  await tick()
  expect((page.vm as any).$.setupState.messages).toBe(initial)
})
it('shows a list without a size and no round headings before messages', async () => {
  const answer = state({ round: 0, posted: [] }); delete answer.deliberation.n
  const w = await open(fakePanels({ deliberation_state: answer, read: { ok: true, messages: [] } }))
  expect(w.get('.col-lg-8 .card-header').text()).toContain('Panel · a list · started')
  expect(w.text()).toContain('No turns yet.')
  expect(w.find('.col-lg-8 .subheader').exists()).toBe(false)
})
it('shows the live proposal and leaves the choice to the person', async () => {
  const result = fixture('50-deliberation_result'); result.result.outcome = 'open'
  const w = await open(fakePanels({ deliberation_result: result }))
  const card = w.findAll('.col-lg-4 .card').at(-1)!
  expect(card.text()).toContain('So far'); expect(card.text()).toContain('2 of 2 agree')
  expect(card.findAll('li').map(li => li.text())).toEqual(['oak', 'elm'])
  expect(card.text()).toContain('A proposal for you, not a decision. You choose what happens next.')
})
it.each([['15m', '15 minutes'], ['deadlock', 'until it ends'], [undefined, 'No time box']])('shows the time box words for %s', async (time_box, expected) => {
  const w = await open(fakePanels({ deliberation_state: state({ time_box }) }))
  expect(w.get('.col-lg-4 .card-body').text()).toContain(expected)
})
it('shows text drafts agreement references and a centred note', async () => {
  const read = messages()
  read.messages = [{ ...read.messages[0], body: '```deliberation\nposition: agree\ndraft: "Plant trees"\nagree_with: "fern.r1"\n```' }, { ...read.messages[0], seq: 2, kind: 'status_set', body: 'thinking' }]
  const w = await open(fakePanels({ deliberation_state: state({ kind: 'text' }), read }))
  expect(w.text()).toContain('Panel · a text'); expect(w.text()).toContain('Plant trees'); expect(w.text()).toContain('Agrees with fern.r1')
  expect(w.get('.text-center.text-secondary.small.my-2').text()).toBe('juniper · helper set thinking')
})
it('shows none for an empty answer', async () => {
  const result = fixture('50-deliberation_result'); result.result.answer = []
  const w = await open(fakePanels({ deliberation_state: state({ outcome: 'agreed', round: 1 }), deliberation_result: result }))
  expect(w.findAll('.col-lg-4 .card').at(-1)!.text()).toContain('None')
})
it.each([['deadlock', 2, 'The seats stopped moving closer after round 2.'], ['open', 1, 'The time box ran out after round 1.']])('shows the ending sentence for %s', async (outcome, round, expected) => {
  const result = fixture('50-deliberation_result'); result.result.outcome = outcome; result.result.trajectory.rounds = round
  const w = await open(fakePanels({ deliberation_state: state({ outcome, round, expired: outcome === 'open' }), deliberation_result: result }))
  expect(w.text()).toContain(expected)
})
it('shows a partial agreement and dissent without objections', async () => {
  const result = fixture('50-deliberation_result'); result.result.groups[0].members = ['juniper']; result.result.groups.push({ members: ['wren'], weight: 1, answer: ['ash'] }); result.result.dissent = [{ member: 'wren', holdout: false, objections: '' }]
  const w = await open(fakePanels({ deliberation_state: state({ outcome: 'agreed', round: 1, seats: [{ kind: 'helper', name: 'juniper' }, { kind: 'helper', name: 'wren' }] }), deliberation_result: result }))
  expect(w.text()).toContain('1 of 2 seats agreed in round 1.')
  expect(w.get('.list-unstyled li').text()).toBe('wren')
})
it('names the human seat you', async () => {
  const w = await open(fakePanels({ deliberation_state: state({ seats: [{ kind: 'human', name: 'sam' }, { kind: 'helper', name: 'fern' }] }) }))
  expect(w.get('.col-lg-4 .list-group-item').text()).toContain('You · human')
})
it('orders panels by newest creation then by id and previews closed outcomes', async () => {
  const list = rooms(); list.rooms = [['wren', 20], ['fern', 30], ['juniper', 30]].map(([id, created]) => ({ ...list.rooms[0], id, title: id, created }))
  const w = screen(fakePanels({ list_rooms: list, deliberation_state: state({ outcome: 'agreed', round: 1 }) })); await flushPromises()
  const rows = w.findAll('.list-group-item')
  expect(rows.map(row => row.get('.fw-bold').text())).toEqual(['fern', 'juniper', 'wren'])
  for (const row of rows) expect(row.text()).toContain('Agreed')
})
it('queues exactly one cycle when an interjection arrives during a read', async () => {
  let finish!: (answer: Record<string, unknown>) => void
  let pending = false; let active = 0; let maximum = 0
  const fake = fakePanels({ read: async r => {
    active++; maximum = Math.max(maximum, active)
    const answer = pending ? await new Promise<Record<string, unknown>>(resolve => { finish = resolve }) : r?.since ? { ok: true, messages: [] } : messages()
    active--; return answer
  } })
  const w = await open(fake); pending = true; await tick()
  const count = fake.calls.filter(c => c.op === 'read').length
  await w.get('textarea').setValue('Plant oak'); await button(w, 'Interject').trigger('click'); await flushPromises()
  expect(fake.calls.filter(c => c.op === 'read')).toHaveLength(count)
  pending = false; finish({ ok: true, messages: [] }); await flushPromises(); await vi.advanceTimersByTimeAsync(0); await flushPromises()
  expect(fake.calls.filter(c => c.op === 'read')).toHaveLength(count + 1)
  expect(maximum).toBe(1)
  await vi.advanceTimersByTimeAsync(4999); expect(fake.calls.filter(c => c.op === 'read')).toHaveLength(count + 1)
})

it('shows no round subheaders when there are no messages', async () => {
  const w = await open(fakePanels({ deliberation_state: state({ round: 0, posted: [] }), read: { ok: true, messages: [] } }))
  expect(w.text()).toContain('No turns yet.')
  expect(w.find('.col-lg-8 .subheader').exists()).toBe(false)
})

it('shows time left and native progress from the polled clock', async () => {
  vi.setSystemTime(new Date(2000000))
  const w = await open(fakePanels({ deliberation_state: state({ time_box: '1h', time_box_ends: 2000 + 34 * 60 }) }))
  expect(w.text()).toContain('34 min left')
  expect(w.get('progress').attributes('value')).toBe('43')
  expect(w.get('progress').attributes('aria-label')).toBe('43% of the time used')
})
it.each([{ outcome: 'agreed' }, { expired: true }])('hides time progress after ending %j', async ending => {
  const w = await open(fakePanels({ deliberation_state: state({ time_box_ends: 4040, ...ending }) }))
  expect(w.find('progress').exists()).toBe(false)
})

it.each([
  { time_box: '1h', seconds: 2010, minutes: 34, used: 44 },
  { time_box: '15m', seconds: 300, minutes: 5, used: 67 },
  { time_box: '15m', seconds: -120, minutes: 0, used: 100 },
  { time_box: '15m', seconds: 1000, minutes: 17, used: 0 },
])('shows rounded minutes and bounded progress for an open box %j', async ({ time_box, seconds, minutes, used }) => {
  vi.setSystemTime(new Date(2000000))
  const w = await open(fakePanels({ deliberation_state: state({ time_box, time_box_ends: 2000 + seconds }) }))
  expect(w.text()).toContain(`${minutes} min left`)
  expect(w.get('progress').attributes('value')).toBe(String(used))
})
it('tells a helper under the person name from the person in a panel note', async () => {
  const read = messages()
  const helper = { kind: 'helper', name: 'sam' }
  const person = { kind: 'human', name: 'sam' }
  read.messages = [read.messages[0],
    { ...read.messages[0], seq: 2, author: helper, body: 'I agree' },
    { ...read.messages[0], seq: 3, kind: 'status_set', author: helper, body: 'plan: Rest' },
    { ...read.messages[0], seq: 4, kind: 'status_set', author: person, body: 'plan: Rest' },
  ]
  const w = await open(fakePanels({ read }))
  expect(w.findAll('.text-center.text-secondary.small.my-2').map(note => note.text())).toEqual([
    'sam · helper: I agree', 'sam · helper set plan: Rest', 'You set plan: Rest',
  ])
})
it('names the kind of another person who interjects', async () => {
  const read = messages()
  read.messages.push({ ...read.messages[1], seq: 3, author: { kind: 'human', name: 'You' }, body: 'Plant more' })
  const w = await open(fakePanels({ read }))
  expect(w.findAll('.border-warning .fw-bold').map(name => name.text())).toEqual(['You', 'You · person'])
})
