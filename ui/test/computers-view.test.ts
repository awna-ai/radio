import { mount, flushPromises } from '@vue/test-utils'
import { afterEach, beforeEach, expect, it, vi } from 'vitest'
import Computers from '../src/views/Computers.vue'
import { radioTransport } from '../src/transport'
import { radioWordsKey, type RadioWords } from '../src/words'
import { formatWhen } from '../src/when'
import { fixture, fixtureTransport } from './fake-transport'
const words = { deliberations: 'Panels', deliberation: 'Panel', thisComputer: 'this computer', person: 'sam' }
const mounted: ReturnType<typeof mount>[] = []
beforeEach(() => { localStorage.clear(); vi.useFakeTimers(); vi.setSystemTime(new Date(2000000)) })
afterEach(() => { mounted.splice(0).forEach(w => w.unmount()); vi.useRealTimers(); vi.restoreAllMocks() })
function screen(fake = fixtureTransport(), props = {}, hostWords: RadioWords = words) {
  const w = mount(Computers, { props: { apps: [], ...props }, global: { provide: { [radioTransport.key as symbol]: fake, [radioWordsKey as symbol]: hostWords } } }); mounted.push(w); return w
}
function button(w: ReturnType<typeof screen>, text: string) { return w.findAll('button').find(b => b.text() === text)! }
function computer(state = 'pending', extra = {}) { return { id: 'a'.repeat(64), name: 'birch', state, trusted: false, ...extra } }
function fakeList(state = 'pending', overrides: Parameters<typeof fixtureTransport>[0] = {}) { return fixtureTransport({ computer_accept: { ok: true, computer: computer('accepted') }, computer_block: { ok: true, computer: computer('blocked') }, computer_trust: { ok: true, computer: computer('accepted', { trusted: true }) }, computer_remove: { ok: true, delivered: 1 }, computer_list: { ok: true, computers: [computer(state)] }, ...overrides }) }
function code() { return { ...fixture('19-code_create'), code: 'rj1.secret-code', code_id: 'join-id', expires_at: 2900 } }
async function tick() { await vi.advanceTimersByTimeAsync(5000); await flushPromises() }
async function pairing(overrides: Parameters<typeof fixtureTransport>[0] = {}) {
  const fake = fixtureTransport({ code_create: code(), ...overrides }); const w = screen(fake); await flushPromises()
  await button(w, 'Add a computer').trigger('click'); await flushPromises(); return { w, fake }
}
it('loads computers then shows this computer and the empty row', async () => {
  let finish!: (answer: Record<string, unknown>) => void
  const w = screen(fixtureTransport({ computer_list: () => new Promise(resolve => { finish = resolve }) }))
  expect(w.text()).toContain('Loading computers…'); finish(fixture('23-computer_list')); await flushPromises()
  expect(w.findAll('thead th').map(th => th.text())).toEqual(['Computer', 'Status', 'Last seen', ''])
  expect(w.get('tbody tr').findAll('td').map(td => td.text())).toEqual(['0.0.0 this computer', 'Online', 'now', ''])
  expect(w.get('tbody tr .status').classes()).toContain('status-green')
  expect(w.get('td[colspan="4"]').text()).toBe('No other computers yet. Add one with a code.')
})
const alone = 'This computer is in no network of yours, so no other computer can be added here.'
const recovery = 'Radio then writes a recovery key to a file named recovery.key: move the key into a password manager, then delete the file.'
function emptyRow(w: ReturnType<typeof screen>) { return w.get('td[colspan="4"]').findAll('div').map(line => line.text()) }
it('says so while this computer is in no network, and offers no code', async () => {
  const w = screen(fixtureTransport({ computer_list: { ok: false, error: 'not in a fleet' } })); await flushPromises()
  expect(w.find('.alert').exists()).toBe(false)
  expect(w.findAll('tbody tr')).toHaveLength(2)
  expect(w.get('tbody tr').text()).toBe('0.0.0 this computerOnlinenow')
  expect(button(w, 'Add a computer').attributes('disabled')).toBeDefined()
})
it('says how to start a first network with Radio’s own command when the host names no place', async () => {
  const w = screen(fixtureTransport({ computer_list: { ok: false, error: 'not in a fleet' } })); await flushPromises()
  expect(emptyRow(w)).toEqual([alone, `To start your first network, run radio network init <name> in a terminal, with a short lowercase name such as home. ${recovery}`])
  expect(w.findAll('td[colspan="4"] code').map(code => code.text())).toEqual(['radio network init <name>', 'recovery.key'])
})
it('says to start a first network in the place the host names, and not with the command', async () => {
  const w = screen(fixtureTransport({ computer_list: { ok: false, error: 'not in a fleet' } }), {}, { ...words, networkStart: 'Networks in the app' }); await flushPromises()
  expect(emptyRow(w)).toEqual([alone, `To start your first network, use Networks in the app. ${recovery}`])
  expect(w.findAll('td[colspan="4"] code').map(code => code.text())).toEqual(['recovery.key'])
})
it('says so when another computer removes this one, and recovers', async () => {
  let answer: Record<string, unknown> = { ok: true, computers: [computer('accepted')] }
  const w = screen(fixtureTransport({ computer_list: () => answer })); await flushPromises()
  expect(w.text()).toContain('birch'); answer = { ok: false, error: 'not in a fleet' }; await tick()
  expect(w.text()).not.toContain('birch'); expect(w.text()).toContain(alone)
  answer = { ok: true, computers: [] }; await tick()
  expect(w.text()).toContain('No other computers yet. Add one with a code.')
  expect(button(w, 'Add a computer').attributes('disabled')).toBeUndefined()
})
it('puts away an open code when this computer is removed', async () => {
  let answer: Record<string, unknown> = { ok: true, computers: [] }
  const { w } = await pairing({ computer_list: () => answer, code_revoke: { ok: true, removed: true } })
  expect(w.text()).toContain('Works once.'); answer = { ok: false, error: 'not in a fleet' }; await tick()
  expect(w.text()).not.toContain('Works once.'); expect(w.text()).toContain(alone); expect(w.emitted('changed')).toHaveLength(1)
})
it('keeps the list and shows an alert on any other refusal', async () => {
  let answer: Record<string, unknown> = { ok: true, computers: [computer('accepted')] }
  const w = screen(fixtureTransport({ computer_list: () => answer })); await flushPromises()
  answer = { ok: false, error: 'not in a fleet yet' }; await tick()
  expect(w.text()).toContain('birch'); expect(w.get('.alert').text()).toBe('not in a fleet yet')
})
it.each([
  ['accepted', true, 'Trusted', 'green', ['Block', 'Remove']], ['accepted', false, 'Accepted', 'green', ['Trust', 'Block', 'Remove']],
  ['pending', false, 'Asking to join', 'yellow', ['Accept', 'Refuse']], ['blocked', false, 'Blocked', 'red', ['Accept']],
  ['removed', false, 'Removed', 'secondary', []], ['left', false, 'Left', 'secondary', []], ['new', false, 'Unknown', 'secondary', []],
])('shows %s trusted %s', async (state, trusted, label, color, buttons) => {
  const w = screen(fixtureTransport({ computer_list: { ok: true, computers: [computer(state, { trusted, name: null })] } })); await flushPromises()
  const row = w.findAll('tbody tr')[1]
  expect(row.get('span[title]').text()).toBe(`${'a'.repeat(12)}…`); expect(row.get('span[title]').attributes('title')).toBe('a'.repeat(64))
  expect(row.get('.status').text()).toBe(label); expect(row.get('.status').classes()).toContain(`status-${color}`)
  expect(row.findAll('button').map(b => b.text())).toEqual(buttons)
})
it.each([['pending', 'Accept', 'computer_accept'], ['blocked', 'Accept', 'computer_accept'], ['pending', 'Refuse', 'computer_block'], ['accepted', 'Block', 'computer_block'], ['accepted', 'Trust', 'computer_trust']])('acts on %s with %s by id and refreshes', async (state, label, op) => {
  let finish!: (answer: Record<string, unknown>) => void
  const fake = fakeList(state, { [op]: () => new Promise(resolve => { finish = resolve }) }); const w = screen(fake); await flushPromises()
  await button(w, label).trigger('click')
  expect(fake.calls.at(-1)).toEqual({ op, request: { computer: 'a'.repeat(64) } })
  expect(w.findAll('tbody button').every(b => b.attributes('disabled') !== undefined)).toBe(true)
  finish({ ok: true }); await flushPromises()
  expect(fake.calls.filter(c => c.op === 'computer_list')).toHaveLength(2); expect(w.emitted('changed')).toEqual([[]])
})
it('asks before removing and Keep sends nothing', async () => {
  const fake = fakeList('accepted'); const w = screen(fake); await flushPromises()
  await button(w, 'Remove').trigger('click'); expect(button(w, 'Remove from every computer').classes()).toContain('btn-danger')
  await button(w, 'Keep').trigger('click'); expect(fake.calls.map(c => c.op)).toEqual(['computer_list', 'about'])
  await button(w, 'Remove').trigger('click'); await button(w, 'Remove from every computer').trigger('click'); await flushPromises()
  expect(fake.calls.find(c => c.op === 'computer_remove')?.request).toEqual({ computer: 'a'.repeat(64) })
})
it.each([['not allowed', 'alert-danger'], ['still telling the other computers; check computer_list later', 'alert-warning']])('shows the action refusal %s', async (error, color) => {
  const fake = fakeList('pending', { computer_accept: { ok: false, error } }); const w = screen(fake); await flushPromises()
  await button(w, 'Accept').trigger('click'); await flushPromises()
  expect(w.get(`.${color}`).text()).toBe(`birch: ${error}`); expect(w.emitted('changed')).toEqual([[]])
  await button(w, 'Refuse').trigger('click'); await flushPromises(); expect(w.find('[role="alert"]').exists()).toBe(false)
})
it.each(['unreachable', { ok: false, error: 'not allowed' }, { ok: true, computers: null }])('shows a first list error %j', async answer => {
  const start = vi.fn(); const w = screen(fixtureTransport({ computer_list: answer as any }), { onStartRadio: start }); await flushPromises()
  if (answer === 'unreachable') {
    expect(w.text()).toContain("Radio isn't running"); expect(w.text()).toContain('Your computers are saved, but none can connect until Radio starts again.')
    await button(w, 'Start Radio').trigger('click'); expect(start).toHaveBeenCalledOnce()
    await button(w, 'See the log').trigger('click'); expect(w.emitted('log')).toEqual([[]])
  } else expect(w.text()).toContain("Computers can't be shown")
})
it('polls after each completed cycle and stops on unmount, keeping good rows on failure', async () => {
  let fail = false; let finish!: (answer: Record<string, unknown>) => void; let pending = false
  const fake = fakeList('pending', { computer_list: () => pending ? new Promise(resolve => { finish = resolve }) : fail ? 'unreachable' : { ok: true, computers: [computer()] } })
  const w = screen(fake); await flushPromises(); await vi.advanceTimersByTimeAsync(4999); expect(fake.calls.map(c => c.op)).toEqual(['computer_list', 'about'])
  fail = true; await vi.advanceTimersByTimeAsync(1); await flushPromises(); expect(w.text()).toContain('birch'); expect(w.get('.alert-danger').text()).toBe('Radio is not reachable')
  fail = false; pending = true; await tick(); const count = fake.calls.length; await vi.advanceTimersByTimeAsync(20000); expect(fake.calls).toHaveLength(count)
  finish({ ok: true, computers: [] }); await flushPromises(); expect(w.find('.alert-danger').exists()).toBe(false)
  w.unmount(); await tick(); expect(fake.calls).toHaveLength(count)
})
it('makes a code only on click and copies only on click, with a fallback', async () => {
  let finish!: (answer: Record<string, unknown>) => void
  const writeText = vi.fn().mockRejectedValue(new Error('no clipboard')); Object.defineProperty(navigator, 'clipboard', { configurable: true, value: { writeText } })
  const fake = fixtureTransport({ code_create: () => new Promise(resolve => { finish = resolve }) }); const w = screen(fake); await flushPromises()
  expect(fake.calls.some(c => c.op === 'code_create')).toBe(false)
  await button(w, 'Add a computer').trigger('click'); expect(w.text()).toContain('Making a code…'); expect(button(w, 'Add a computer').attributes('disabled')).toBeDefined()
  expect(fake.calls.at(-1)).toEqual({ op: 'code_create', request: { ttl: 900 } }); finish(code()); await flushPromises()
  expect(w.text()).toContain('rj1.secret-code'); expect(w.text()).toContain('Works once. Expires in 15 minutes.'); expect(writeText).not.toHaveBeenCalled()
  expect(w.get('.font-monospace').classes()).toEqual(expect.arrayContaining(['h3', 'text-break', 'user-select-all']))
  await button(w, 'Copy the code').trigger('click'); await flushPromises(); expect(writeText).toHaveBeenCalledWith('rj1.secret-code'); expect(w.text()).toContain('Select the code and copy it')
  expect(JSON.stringify(localStorage)).not.toContain('rj1.secret-code'); expect(JSON.stringify(w.emitted())).not.toContain('rj1.secret-code')
})
it('copies successfully and falls back when the clipboard is missing', async () => {
  const writeText = vi.fn().mockResolvedValue(undefined); Object.defineProperty(navigator, 'clipboard', { configurable: true, value: { writeText } })
  const { w } = await pairing(); await button(w, 'Copy the code').trigger('click'); await flushPromises(); expect(writeText).toHaveBeenCalledWith('rj1.secret-code'); expect(w.text()).toContain('Copy the code')
  Object.defineProperty(navigator, 'clipboard', { configurable: true, value: undefined })
  await button(w, 'Copy the code').trigger('click'); await flushPromises(); expect(w.text()).toContain('Select the code and copy it')
})
it('keeps a code on a refused cancel then closes after a successful revoke', async () => {
  let fail = true; const { w, fake } = await pairing({ code_revoke: () => fail ? { ok: false, error: 'not allowed' } : fixture('21-code_revoke') })
  await button(w, 'Cancel this code').trigger('click'); await flushPromises()
  expect(fake.calls.at(-1)).toEqual({ op: 'code_revoke', request: { id: 'join-id' } }); expect(w.get('.alert-danger').text()).toBe('not allowed'); expect(w.text()).toContain('rj1.secret-code')
  fail = false; await button(w, 'Cancel this code').trigger('click'); await flushPromises(); expect(w.find('.font-monospace').exists()).toBe(false); expect(w.find('.pairing').exists()).toBe(false)
})
it('expires a code, removes the secret, and makes another', async () => {
  const { w, fake } = await pairing({ code_create: { ...code(), expires_at: 2005 } })
  expect(w.text()).toContain('Expires in 1 minute.'); await tick(); expect(w.text()).not.toContain('rj1.secret-code'); expect(w.text()).toContain('This code has expired.')
  expect(fake.calls.some(c => c.op === 'code_revoke')).toBe(false)
  await button(w, 'Make a new code').trigger('click'); await flushPromises(); expect(fake.calls.filter(c => c.op === 'code_create')).toHaveLength(2)
  await button(w, 'Close').trigger('click'); expect(w.find('.pairing').exists()).toBe(false)
})
it('revokes a shown code on unmount but never without one', async () => {
  const { w, fake } = await pairing(); w.unmount(); await flushPromises(); expect(fake.calls.at(-1)).toEqual({ op: 'code_revoke', request: { id: 'join-id' } })
  const empty = fixtureTransport(); const other = screen(empty); await flushPromises(); other.unmount(); expect(empty.calls.some(c => c.op === 'code_revoke')).toBe(false)
})
it('revokes a code whose creation finishes after unmount', async () => {
  let finish!: (answer: Record<string, unknown>) => void
  const fake = fixtureTransport({ code_create: () => new Promise(resolve => { finish = resolve }) }); const w = screen(fake); await flushPromises()
  await button(w, 'Add a computer').trigger('click'); w.unmount(); finish(code()); await flushPromises()
  expect(fake.calls.at(-1)).toEqual({ op: 'code_revoke', request: { id: 'join-id' } })
})
it.each([{ ok: false, error: 'not in a fleet' }, 'unreachable', { ok: true, code: 12 }])('shows a failed code creation %j and Close', async answer => {
  const { w } = await pairing({ code_create: answer as any }); expect(w.find('.alert-danger').exists()).toBe(true)
  if (typeof answer === 'object' && answer.ok === false) expect(w.text()).toContain('not in a fleet')
  await button(w, 'Close').trigger('click'); expect(w.find('.pairing').exists()).toBe(false)
})
it('reads each app and shows newest files as text', async () => {
  const entry = fixture('90-deliveries').deliveries[0]
  const fake = fakeList('pending', { computer_list: { ok: true, computers: [computer('pending', { name: '<b>x</b>' })] }, deliveries: r => ({ ok: true, deliveries: [{ ...entry, name: r?.app === 'notes' ? '<b>x</b>' : 'letter', at: r?.app === 'notes' ? 1 : 2 }] }) })
  const w = screen(fake, { apps: ['notes', 'atlas'] }); await flushPromises()
  expect(fake.calls.filter(c => c.op === 'deliveries').map(c => c.request)).toEqual([{ app: 'notes', after: 0, limit: 500 }, { app: 'atlas', after: 0, limit: 500 }])
  expect(w.findAll('.list-group-item').map(r => r.text())).toEqual([expect.stringContaining('From birch · atlas · 5 B'), expect.stringContaining('From birch · notes · 5 B')])
  expect(w.text()).toContain('<b>x</b>'); expect(w.find('b').exists()).toBe(false)
})
it('pages 500 files and resumes from the highest id', async () => {
  const entry = fixture('90-deliveries').deliveries[0]
  const fake = fixtureTransport({ deliveries: r => ({ ok: true, deliveries: r?.after === 0 ? Array.from({ length: 500 }, (_, i) => ({ ...entry, id: i + 1, at: i + 1, name: `file-${i + 1}` })) : r?.after === 500 ? [{ ...entry, id: 501, at: 501, name: 'latest' }] : [] }) })
  const w = screen(fake, { apps: ['notes'] }); await flushPromises()
  expect(w.findAll('.list-group-item')).toHaveLength(20); expect(w.findAll('.list-group-item')[0].text()).toContain('latest')
  expect(fake.calls.filter(c => c.op === 'deliveries').map(c => c.request?.after)).toEqual([0, 500]); await tick()
  expect(fake.calls.filter(c => c.op === 'deliveries').at(-1)?.request?.after).toBe(501)
})
it.each(['the app is not registered', 'the link is not set up'])('skips %s for one app', async error => {
  const w = screen(fixtureTransport({ deliveries: r => r?.app === 'notes' ? { ok: false, error } : fixture('90-deliveries') }), { apps: ['notes', 'atlas'] }); await flushPromises()
  expect(w.text()).toContain('letter'); expect(w.find('.alert-danger').exists()).toBe(false)
})
it('keeps files on errors then clears the alert on a good cycle and shows an empty card', async () => {
  let fail = false; const w = screen(fixtureTransport({ deliveries: () => fail ? { ok: false, error: 'files failed' } : fixture('90-deliveries') }), { apps: ['notes'] }); await flushPromises()
  fail = true; await tick(); expect(w.text()).toContain('letter'); expect(w.get('.alert-danger').text()).toBe('files failed')
  fail = false; await tick(); expect(w.find('.alert-danger').exists()).toBe(false)
  const empty = screen(); await flushPromises(); expect(empty.text()).toContain('No files yet.')
})
it('limits a deliveries cycle to twenty pages and keeps fifty per app', async () => {
  const entry = fixture('90-deliveries').deliveries[0]
  let id = 0; let polling = false
  const fake = fixtureTransport({ deliveries: r => ({ ok: true, deliveries: polling ? [] : Array.from({ length: 500 }, () => ({ ...entry, id: ++id, at: id, name: `file-${id}` })) }) })
  const w = screen(fake, { apps: ['notes'] }); await flushPromises()
  expect(fake.calls.filter(c => c.op === 'deliveries')).toHaveLength(20)
  expect(w.findAll('.list-group-item')).toHaveLength(20); expect(w.findAll('.list-group-item')[0].text()).toContain('file-10000')
  polling = true; await tick(); expect(fake.calls.filter(c => c.op === 'deliveries').at(-1)?.request?.after).toBe(10000)
})
it('reports an unreachable action and refreshes after it', async () => {
  const fake = fakeList('pending', { computer_accept: 'unreachable' }); const w = screen(fake); await flushPromises()
  await button(w, 'Accept').trigger('click'); await flushPromises()
  expect(w.get('.alert-danger').text()).toBe('birch: Radio is not reachable'); expect(fake.calls.filter(c => c.op === 'computer_list')).toHaveLength(2)
})
it.each(['constructor', '__proto__', 'toString'])('shows Unknown for the unfamiliar state %s', async state => {
  const w = screen(fakeList(state)); await flushPromises(); const row = w.findAll('tbody tr')[1]
  expect(row.get('.status').text()).toBe('Unknown'); expect(row.findAll('button')).toHaveLength(0)
})
it('chooses warning colour from the refusal rather than the computer name', async () => {
  const w = screen(fakeList('pending', { computer_list: { ok: true, computers: [computer('pending', { name: 'birch: still telling the other computers' })] }, computer_accept: { ok: false, error: 'not allowed' } })); await flushPromises()
  await button(w, 'Accept').trigger('click'); await flushPromises()
  expect(w.get('[role="alert"]').classes()).toContain('alert-danger')
})
it('revokes an unreadable successful code answer by its id', async () => {
  const { w, fake } = await pairing({ code_create: { ok: true, code: 'rj1.x', code_id: 'c1', expires_at: 'soon' } })
  expect(w.get('[role="alert"]').text()).toBe('Radio sent an answer this screen cannot read')
  expect(fake.calls).toContainEqual({ op: 'code_revoke', request: { id: 'c1' } })
})
it('expires on its own clock while the computers poll is stalled', async () => {
  let lists = 0
  const { w } = await pairing({
    code_create: { ...code(), expires_at: 2006 },
    computer_list: () => ++lists === 1 ? fixture('23-computer_list') : new Promise(() => {}),
  })
  await vi.advanceTimersByTimeAsync(6000); await flushPromises()
  expect(w.text()).toContain('This code has expired.')
  expect(w.find('.font-monospace').exists()).toBe(false)
})
it('counts a fresh code from its answer time rather than the last poll', async () => {
  const fake = fixtureTransport({ code_create: () => ({ ...code(), expires_at: Date.now() / 1000 + 900 }) })
  const w = screen(fake); await flushPromises()
  await vi.advanceTimersByTimeAsync(1000)
  await button(w, 'Add a computer').trigger('click'); await flushPromises()
  expect(w.text()).toContain('Expires in 15 minutes.')
  expect(w.text()).not.toContain('16 minutes')
})
it.each([
  [null, null, ''],
  ['b'.repeat(64), 'alder', ' · invited by alder'],
  ['b'.repeat(64), null, ` · invited by ${'b'.repeat(12)}…`],
  ['c'.repeat(64), 'alder', ` · invited by ${'c'.repeat(12)}…`],
])('shows the pending key and inviter %s', async (invited_by, name, inviter) => {
  const w = screen(fixtureTransport({ computer_list: { ok: true, computers: [computer('pending', { invited_by }), computer('accepted', { id: 'b'.repeat(64), name })] } })); await flushPromises()
  expect(w.findAll('tbody tr')[1].get('.text-secondary.small').text()).toBe(`Key ${'a'.repeat(12)}…${inviter}`)
  expect(w.findAll('tbody tr')[2].find('.text-secondary.small').exists()).toBe(false)
})
it('disables adding until the first computers answer arrives', async () => {
  let finish!: (answer: Record<string, unknown>) => void
  const fake = fixtureTransport({ computer_list: () => new Promise(resolve => { finish = resolve }) })
  const w = screen(fake)
  expect(button(w, 'Add a computer').attributes('disabled')).toBeDefined()
  await button(w, 'Add a computer').trigger('click')
  expect(fake.calls.some(call => call.op === 'code_create')).toBe(false)
  finish(fixture('23-computer_list')); await flushPromises()
  expect(button(w, 'Add a computer').attributes('disabled')).toBeUndefined()
})
it('keeps pairing through an unreachable poll and recovery until the code is cancelled', async () => {
  let fail = false
  const { w, fake } = await pairing({ computer_list: () => fail ? 'unreachable' : fixture('23-computer_list') })
  expect(w.get('.font-monospace').text()).toBe('rj1.secret-code')
  fail = true; await tick()
  expect(w.find('.pairing').exists()).toBe(true)
  expect(w.get('.font-monospace').text()).toBe('rj1.secret-code')
  fail = false; await tick()
  expect(w.find('.pairing').exists()).toBe(true)
  expect(w.get('.font-monospace').text()).toBe('rj1.secret-code')
  expect(fake.calls.some(call => call.op === 'code_revoke')).toBe(false)
  await button(w, 'Cancel this code').trigger('click'); await flushPromises()
  expect(w.find('.pairing').exists()).toBe(false)
  expect(fake.calls).toContainEqual({ op: 'code_revoke', request: { id: 'join-id' } })
  expect(fake.calls.filter(call => call.op === 'code_create')).toHaveLength(1)
  expect(button(w, 'Add a computer').attributes('disabled')).toBeUndefined()
})
it('reads files as soon as the app names arrive', async () => {
  const fake = fixtureTransport({ deliveries: fixture('90-deliveries') }); const w = screen(fake); await flushPromises()
  expect(fake.calls.some(call => call.op === 'deliveries')).toBe(false)
  await w.setProps({ apps: ['notes'] }); await flushPromises()
  expect(fake.calls).toContainEqual({ op: 'deliveries', request: { app: 'notes', after: 0, limit: 500 } })
  expect(w.text()).toContain('letter')
})
it('drops removed apps files and cursors before an app returns', async () => {
  let empty = false
  const fake = fixtureTransport({ deliveries: () => empty ? { ok: true, deliveries: [] } : fixture('90-deliveries') })
  const w = screen(fake, { apps: ['notes'] }); await flushPromises()
  expect(w.text()).toContain('letter')
  await w.setProps({ apps: [] }); await flushPromises()
  expect(w.text()).not.toContain('letter')
  empty = true; await w.setProps({ apps: ['notes'] }); await flushPromises(); await tick()
  expect(fake.calls.filter(call => call.op === 'deliveries').at(-1)?.request?.after).toBe(0)
  expect(w.text()).not.toContain('letter')
})
it('queues changed apps behind a running cycle without overlapping reads', async () => {
  let finish!: (answer: Record<string, unknown>) => void; let lists = 0
  const fake = fixtureTransport({ computer_list: () => ++lists === 1 ? new Promise(resolve => { finish = resolve }) : fixture('23-computer_list') })
  const w = screen(fake)
  await w.setProps({ apps: ['notes'] }); await w.setProps({ apps: ['notes'] }); await flushPromises()
  expect(fake.calls.filter(call => call.op === 'computer_list')).toHaveLength(1)
  finish(fixture('23-computer_list')); await flushPromises(); await vi.advanceTimersByTimeAsync(0); await flushPromises()
  expect(fake.calls.filter(call => call.op === 'computer_list')).toHaveLength(2)
  expect(fake.calls.some(call => call.op === 'deliveries' && call.request?.app === 'notes')).toBe(true)
  await w.setProps({ apps: ['notes'] }); await flushPromises()
  expect(fake.calls.filter(call => call.op === 'computer_list')).toHaveLength(2)
})
it.each(['pending', 'blocked', 'removed', 'left', 'new', 'absent'])('closes Remove confirmation when polling shows %s', async state => {
  let current = 'accepted'
  const w = screen(fakeList('accepted', { computer_list: () => ({ ok: true, computers: current === 'absent' ? [] : [computer(current)] }) })); await flushPromises()
  await button(w, 'Remove').trigger('click'); expect(button(w, 'Remove from every computer')).toBeDefined()
  current = state; await tick()
  expect(button(w, 'Remove from every computer')).toBeUndefined()
  current = 'accepted'; await tick()
  expect(button(w, 'Remove from every computer')).toBeUndefined()
  expect(button(w, 'Remove')).toBeDefined()
})

it('uses primary only for the pending rows Accept action', async () => {
  const w = screen(fixtureTransport({ computer_list: { ok: true, computers: [computer('pending'), computer('blocked', { id: 'b' }), computer('accepted', { id: 'c' })] } })); await flushPromises()
  const actions = w.findAll('tbody button')
  expect(actions.filter(control => control.classes().includes('btn-primary')).map(control => control.text())).toEqual(['Accept'])
  expect(w.findAll('tbody tr')[2].findAll('button').every(control => !control.classes().includes('btn-primary'))).toBe(true)
})
it('disables Add while a code is shown and enables it when the card closes', async () => {
  const { w } = await pairing()
  expect(w.find('.font-monospace').exists()).toBe(true)
  expect(button(w, 'Add a computer').attributes('disabled')).toBeDefined()
  await button(w, 'Cancel this code').trigger('click'); await flushPromises()
  expect(w.find('.pairing').exists()).toBe(false)
  expect(button(w, 'Add a computer').attributes('disabled')).toBeUndefined()
})
it.each([{ ok: true }, { ok: false, error: 'not allowed' }])('keeps a new code when an expired codes slow cancel finishes with %j', async answer => {
  let finish!: (answer: Record<string, unknown>) => void; let creates = 0
  const { w } = await pairing({
    code_create: () => ++creates === 1 ? { ...code(), expires_at: 2001 } : { ...code(), code: 'rj1.new-code', code_id: 'next-id' },
    code_revoke: () => new Promise(resolve => { finish = resolve }),
  })
  await button(w, 'Cancel this code').trigger('click')
  await vi.advanceTimersByTimeAsync(1000); await flushPromises()
  await button(w, 'Make a new code').trigger('click'); await flushPromises()
  finish(answer); await flushPromises()
  expect(w.find('[role="alert"]').exists()).toBe(false)
  expect(w.text()).toContain('rj1.new-code')
  expect(w.find('.pairing').exists()).toBe(true)
})
function aboutNamed(name: unknown) { const answer = fixture('100-about'); answer.about.name = name; return answer }
it('names this computer from about, badged with the host\'s word for it', async () => {
  const w = screen(fixtureTransport({ about: aboutNamed('birch-desk') })); await flushPromises()
  const first = w.get('tbody tr')
  expect(first.findAll('td').map(td => td.text())).toEqual(['birch-desk this computer', 'Online', 'now', ''])
  expect(first.get('.badge').text()).toBe('this computer'); expect(first.get('.badge').classes()).toEqual(['badge', 'bg-secondary-lt', 'ms-1'])
  expect(first.findAll('td')[2].classes()).toContain('text-secondary')
})
it.each([null, ''])('keeps the host\'s word with no badge when about names no computer (%j)', async name => {
  const w = screen(fixtureTransport({ about: aboutNamed(name) })); await flushPromises()
  expect(w.get('tbody tr td').text()).toBe('This computer'); expect(w.find('tbody tr .badge').exists()).toBe(false)
})
it('reads about until one read succeeds, never alerting while it fails', async () => {
  let fail = true
  const fake = fixtureTransport({ about: () => fail ? 'unreachable' : aboutNamed('birch-desk') }); const w = screen(fake); await flushPromises()
  expect(w.get('tbody tr td').text()).toBe('This computer'); expect(w.find('.alert').exists()).toBe(false); expect(w.find('td[colspan="4"]').exists()).toBe(true)
  await tick(); expect(fake.calls.filter(c => c.op === 'about')).toHaveLength(2)
  fail = false; await tick(); expect(w.get('tbody tr td').text()).toBe('birch-desk this computer')
  await tick(); await tick(); expect(fake.calls.filter(c => c.op === 'about')).toHaveLength(3); expect(fake.calls.filter(c => c.op === 'computer_list')).toHaveLength(5)
})
it.each([[1990, 'now'], [1970, 'now'], [1969, formatWhen(1969, 2000)], [1960, formatWhen(1960, 2000)], [null, '—'], [undefined, '—']])('shows a computer last seen at %j as %j', async (last_seen, text) => {
  const w = screen(fakeList('accepted', { computer_list: { ok: true, computers: [computer('accepted', { last_seen })] } })); await flushPromises()
  const cell = w.findAll('tbody tr')[1].findAll('td')[2]
  expect(cell.text()).toBe(text); expect(cell.classes()).toContain('text-secondary')
})
it('marks each of the other computers that says it is a shared one, and says nothing of one that doesn’t', async () => {
  const others = [computer('accepted', { shared: true, trusted: true }), computer('accepted', { id: 'b'.repeat(64), name: 'cedar' }), computer('accepted', { id: 'c'.repeat(64), name: 'aspen', shared: false })]
  const w = screen(fakeList('accepted', { computer_list: { ok: true, computers: others } })); await flushPromises()
  const names = w.findAll('tbody tr').map(row => row.get('td').text())
  expect(names).toEqual(['0.0.0 this computer', 'birch shared computer', 'cedar', 'aspen'])
  // The mark changes nothing the person can do, and it is not this computer that is one.
  expect(w.findAll('tbody tr')[1]!.findAll('button').map(b => b.text())).toEqual(['Block', 'Remove'])
  expect(w.find('.card-footer').exists()).toBe(false)
})
