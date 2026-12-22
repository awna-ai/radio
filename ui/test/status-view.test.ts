import { mount, flushPromises } from '@vue/test-utils'
import { afterEach, beforeEach, expect, it, vi } from 'vitest'
import Status from '../src/views/Status.vue'
import { radioTransport } from '../src/transport'
import { radioWordsKey } from '../src/words'
import { formatWhen } from '../src/when'
import { fixture, fixtureTransport } from './fake-transport'
const words = { deliberations: 'Panels', deliberation: 'Panel', thisComputer: 'this computer', person: 'sam' }
const mounted: ReturnType<typeof mount>[] = []
beforeEach(() => { vi.useFakeTimers(); vi.setSystemTime(new Date(2026, 11, 12, 10, 0, 0)) })
afterEach(() => { mounted.splice(0).forEach(w => w.unmount()); vi.useRealTimers() })
function log(lines: string[] = [], cursor = 10, more = false, reset = false) { return { ok: true, log: { lines, cursor, more, reset } } }
function screen(overrides: Parameters<typeof fixtureTransport>[0] = {}, props = {}, hostWords = words) {
  const fake = fixtureTransport({ log_read: log(), ...overrides })
  const w = mount(Status, { props, global: { provide: { [radioTransport.key as symbol]: fake, [radioWordsKey as symbol]: hostWords } } }); mounted.push(w); return { w, fake }
}
function button(w: ReturnType<typeof mount>, text: string) { return w.findAll('button').find(b => b.text() === text)! }
async function tick() { await vi.advanceTimersByTimeAsync(5000); await flushPromises() }
it('shows recorded status and apps with their versions and today', async () => {
  const answer = fixture('100-about'); Object.assign(answer.about, { started_at: Date.now() / 1000, installed_by: 'notes', apps: [{ app: 'notes', app_version: '1.2.0' }, { app: 'atlas', app_version: null }] })
  const { w } = screen({ about: answer }); expect(w.findAll('.datagrid-item').map(i => i.text())).toEqual(['State—', 'Since—', 'Version—', 'Installed by—'])
  await flushPromises(); expect(w.findAll('.datagrid-title').map(i => i.text())).toEqual(['State', 'Since', 'Version', 'Installed by'])
  expect(w.get('.status').text()).toBe('Running'); expect(w.get('.status').classes()).toContain('status-green'); expect(w.find('.status-dot').exists()).toBe(true)
  expect(w.text()).toContain(`Today ${formatWhen(Date.now() / 1000, Date.now() / 1000)}`); expect(w.text()).toContain('0.0.0'); expect(w.text()).toContain('notes1.2.0'); expect(w.text()).toContain('atlas')
})
it.each([['stopping', 'Stopping', 'yellow'], ['other', 'Unknown', 'secondary']])('shows state %s', async (state, label, color) => {
  const answer = fixture('100-about'); answer.about.state = state
  const { w } = screen({ about: answer }); await flushPromises(); expect(w.get('.status').text()).toBe(label); expect(w.get('.status').classes()).toContain(`status-${color}`)
})
it('shows an older since value and an unknown installer, and no apps', async () => {
  const { w } = screen(); await flushPromises(); expect(w.text()).toContain('Unknown'); expect(w.text()).toContain('No app uses Radio yet.'); expect(w.text()).not.toContain('Today')
})
it('shows Not running and dashes when about is unreachable', async () => {
  const { w } = screen({ about: 'unreachable' }); await flushPromises()
  expect(w.get('.status').text()).toBe('Not running'); expect(w.get('.status').classes()).toContain('status-red')
  expect(w.findAll('.datagrid-item').slice(1).map(i => i.text())).toEqual(['Since—', 'Version—', 'Installed by—'])
})
it('offers Restart only for a host callback and refreshes one second after it resolves', async () => {
  const plain = screen(); await flushPromises(); expect(button(plain.w, 'Restart')).toBeUndefined()
  let finish!: () => void; const restart = vi.fn(() => new Promise<void>(resolve => { finish = resolve }))
  const { w, fake } = screen({}, { onRestartRadio: restart }); await flushPromises(); await button(w, 'Restart').trigger('click')
  expect(restart).toHaveBeenCalledOnce(); expect(button(w, 'Restarting…').attributes('disabled')).toBeDefined(); expect(fake.calls.filter(c => c.op === 'about')).toHaveLength(1)
  finish(); await flushPromises(); await vi.advanceTimersByTimeAsync(999); expect(fake.calls.filter(c => c.op === 'about')).toHaveLength(1)
  await vi.advanceTimersByTimeAsync(1); await flushPromises(); expect(fake.calls.filter(c => c.op === 'about')).toHaveLength(2); expect(w.emitted('restarted')).toEqual([[]]); expect(button(w, 'Restart').attributes('disabled')).toBeUndefined()
})
it('sanitises a host restart failure', async () => {
  const { w } = screen({}, { onRestartRadio: () => Promise.reject(new Error('secret')) }); await flushPromises()
  await button(w, 'Restart').trigger('click'); await flushPromises(); expect(w.get('.alert-danger').text()).toBe('Radio could not be restarted.'); expect(w.text()).not.toContain('secret')
})
it('has no off controls and shows the exact host hint only when given', async () => {
  const { w } = screen(); await flushPromises(); expect(w.find('.form-hint').exists()).toBe(false)
  const hint = screen({}, {}, { ...words, offSwitch: 'Services in the app' }); await flushPromises()
  expect(hint.w.get('.form-hint').text()).toBe('To turn Radio off, use Services in the app. Turning it off pauses every room until it starts again.')
  for (const view of [w, hint.w]) { expect(view.text()).not.toContain('Turn off'); expect(view.findAll('button').some(b => /stop|off/i.test(b.text()))).toBe(false) }
})
it('opens the log only through the host action', async () => {
  const plain = screen(); expect(button(plain.w, 'Open the file')).toBeUndefined()
  const open = vi.fn(); const { w } = screen({}, { onOpenLog: open }); await button(w, 'Open the file').trigger('click'); expect(open).toHaveBeenCalledOnce()
})
it('reads newest first and catches up more pages and resets', async () => {
  let cycle = 0
  const { w, fake } = screen({ log_read: r => !r?.after ? log(['first', 'second']) : cycle === 0 && r.after === 10 ? log(['third'], 20, true) : cycle === 0 ? log(['fourth'], 30) : log(['replacement'], 40, false, true) })
  await flushPromises(); expect(fake.calls.find(c => c.op === 'log_read')?.request).toEqual({ limit: 200 }); expect(w.get('pre').text()).toBe('second\nfirst')
  await vi.advanceTimersByTimeAsync(4999); expect(fake.calls.filter(c => c.op === 'log_read')).toHaveLength(1)
  await vi.advanceTimersByTimeAsync(1); await flushPromises(); expect(fake.calls.filter(c => c.op === 'log_read').map(c => c.request)).toEqual([{ limit: 200 }, { after: 10, limit: 200 }, { after: 20, limit: 200 }]); expect(w.get('pre').text()).toBe('fourth\nthird\nsecond\nfirst')
  cycle++; await tick(); expect(w.get('pre').text()).toBe('replacement')
})
it('keeps only 1000 lines and reads at most ten pages per cycle', async () => {
  let id = 0
  const { w, fake } = screen({ log_read: () => log(Array.from({ length: 200 }, () => `line ${++id}`), id, true) }); await flushPromises()
  expect(fake.calls.filter(c => c.op === 'log_read')).toHaveLength(10); expect(w.get('pre').text().split('\n')).toHaveLength(1000)
  expect(w.get('pre').text().split('\n')[0]).toBe('line 2000'); expect(w.get('pre').text().split('\n').at(-1)).toBe('line 1001')
})
it('filters problems and counts all kept lines when none match', async () => {
  let clean = false
  const { w } = screen({ log_read: () => clean ? log(['serve start'], 20, false, true) : log(['serve start', 'serve failed']) }); await flushPromises()
  await w.get('select[aria-label="Show"]').setValue('Problems only'); expect(w.get('pre').text()).toBe('serve failed')
  clean = true; await tick(); expect(w.text()).toContain('No problems in the last 1 lines.'); expect(w.find('pre').exists()).toBe(false)
})
it('shows loading and the empty log', async () => {
  let finish!: (answer: Record<string, unknown>) => void
  const { w } = screen({ log_read: () => new Promise(resolve => { finish = resolve }) }); expect(w.text()).toContain('Reading the log…')
  finish(log()); await flushPromises(); expect(w.text()).toContain('The log is empty.')
})
it.each([['unreachable', 'alert-warning', "Radio isn't running, so its log can't be read here."], [fixture('102-log_read_unreadable'), 'alert-danger', 'the log could not be read'], [{ ok: true, log: {} }, 'alert-danger', 'Radio sent an answer this screen cannot read']])('shows a log error %j', async (answer, color, message) => {
  const { w } = screen({ log_read: answer as any }); await flushPromises(); expect(w.get(`.${color}`).text()).toBe(message)
})
it('keeps lines on a later failed poll and clears the error on recovery', async () => {
  let fail = false; const { w } = screen({ log_read: () => fail ? 'unreachable' : log(['safe']) }); await flushPromises()
  fail = true; await tick(); expect(w.get('pre').text()).toBe('safe'); expect(w.get('.alert-danger').text()).toBe('Radio is not reachable')
  fail = false; await tick(); expect(w.find('.alert-danger').exists()).toBe(false)
})
it('renders remote log and app strings as text', async () => {
  const answer = fixture('100-about'); answer.about.apps = [{ app: '<b>notes</b>', app_version: '<i>1</i>' }]
  const { w } = screen({ about: answer, log_read: log(['<script>bad()</script>']) }); await flushPromises()
  expect(w.get('pre').text()).toBe('<script>bad()</script>'); expect(w.text()).toContain('<b>notes</b>'); expect(w.find('script, b, i').exists()).toBe(false)
})
it('never overlaps log cycles and stops after unmount', async () => {
  let finish!: (answer: Record<string, unknown>) => void
  const { w, fake } = screen({ log_read: () => new Promise(resolve => { finish = resolve }) }); await vi.advanceTimersByTimeAsync(20000)
  expect(fake.calls.filter(c => c.op === 'log_read')).toHaveLength(1); w.unmount(); finish(log(['late'], 10, true)); await flushPromises(); await tick()
  expect(fake.calls.filter(c => c.op === 'log_read')).toHaveLength(1)
})
it('shows a blank log line in pre rather than reporting no problems', async () => {
  const { w } = screen({ log_read: log(['']) }); await flushPromises()
  expect(w.find('pre').exists()).toBe(true); expect(w.text()).not.toContain('No problems')
})
it('continues a reset page even when its cursor equals the previous log cursor', async () => {
  let page = 0
  const { w, fake } = screen({ log_read: () => ++page === 1 ? log(['old'], 10) : page === 2 ? log(['new first'], 10, true, true) : log(['new second'], 20) })
  await flushPromises(); await tick()
  expect(fake.calls.filter(c => c.op === 'log_read')).toHaveLength(3); expect(w.get('pre').text()).toBe('new second\nnew first')
})
it.each(['pending', 'unreachable'])('shows a dash for apps while about is %s', async state => {
  const { w } = screen({ about: state === 'pending' ? () => new Promise(() => {}) : 'unreachable' })
  await flushPromises()
  expect(w.get('.card-body.border-top').text()).toBe('Apps using Radio—')
  expect(w.text()).not.toContain('No app uses Radio yet.')
})
it('omits the status footer without restart or an off-switch hint', async () => {
  const { w } = screen(); await flushPromises()
  expect(w.find('.card-footer').exists()).toBe(false)
})
it.each(['ok', 'refused', 'unreachable'])('ignores an older about answer that is %s', async result => {
  let finish!: (answer: Record<string, unknown> | 'unreachable') => void; let reads = 0
  const latest = fixture('100-about'); latest.about.version = '2.0.0'; latest.about.apps = [{ app: 'notes' }]
  const { w } = screen({ about: () => ++reads === 1 ? new Promise(resolve => { finish = resolve }) : latest }, { onRestartRadio: () => {} })
  await button(w, 'Restart').trigger('click'); await flushPromises()
  await vi.advanceTimersByTimeAsync(1000); await flushPromises()
  expect(w.text()).toContain('2.0.0')
  finish(result === 'ok' ? fixture('100-about') : result === 'refused' ? { ok: false, error: 'not allowed' } : 'unreachable'); await flushPromises()
  expect(w.text()).toContain('2.0.0')
  expect(w.get('.card-body.border-top').text()).toContain('notes')
  expect(w.get('.status').text()).toBe('Running')
})
it.each(['ready', 'restarting', 'failed', 'not running'])('has no off control with Restart while %s', async state => {
  const onRestartRadio = state === 'restarting' ? () => new Promise(() => {}) : state === 'failed' ? () => Promise.reject(new Error('secret')) : () => {}
  const { w } = screen({ about: state === 'not running' ? 'unreachable' : fixture('100-about') }, { onRestartRadio })
  await flushPromises()
  if (state === 'restarting' || state === 'failed') { await button(w, 'Restart').trigger('click'); await flushPromises() }
  if (state === 'restarting') expect(button(w, 'Restarting…').attributes('disabled')).toBeDefined()
  if (state === 'failed') expect(w.text()).toContain('Radio could not be restarted.')
  if (state === 'not running') expect(w.get('.status').text()).toBe('Not running')
  expect(w.text()).not.toContain('Turn off')
  expect(w.findAll('button').some(control => /stop|off/i.test(control.text()))).toBe(false)
  expect(w.find('.form-hint').exists()).toBe(false)
})
it('counts each app\'s assistants in place of its version, and keeps the version when the count is unknown', async () => {
  const answer = fixture('100-about'); answer.about.apps = [{ app: 'atlas', app_version: '1.0.0', members: 0 }, { app: 'birch', app_version: '2.0.0', members: 1 }, { app: 'cedar', members: 2 }, { app: 'dune', app_version: '3.0.0' }, { app: 'elm', app_version: null }]
  const { w } = screen({ about: answer }); await flushPromises()
  const rows = w.findAll('.border-top .d-flex')
  expect(rows.map(r => r.text())).toEqual(['atlas0 assistants', 'birch1 assistant', 'cedar2 assistants', 'dune3.0.0', 'elm'])
  expect(rows.map(r => r.findAll('span.text-secondary').length)).toEqual([1, 1, 1, 1, 0])
})
