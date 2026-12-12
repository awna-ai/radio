import { expect, it } from 'vitest'
import { formatLogLine, isProblem, readLog } from '../src/log'
import { fixture, fixtureTransport } from './fake-transport'

it('formats same-day and earlier-day times locally and keeps other lines unchanged', () => {
  const date = new Date(2026, 11, 12, 9, 8, 7); const now = date.getTime() / 1000
  const stamp = date.toISOString().replace('.000Z', 'Z')
  expect(formatLogLine(`${stamp} serve start`, now)).toBe('09:08:07  serve start')
  date.setDate(10)
  const earlier = date.toISOString().replace('.000Z', 'Z')
  expect(formatLogLine(`${earlier} serve start`, now)).toBe(`${date.toLocaleDateString(undefined, { month: 'short', day: 'numeric' })} 09:08:07  serve start`)
  expect(formatLogLine('plain text', now)).toBe('plain text')
})
it.each(['serve failed', 'link off error="x"', 'relay push failed', 'relay pusher not started', 'refused notes', 'serve start error="x"', 'link no longer available', 'link unanswered', 'link unavailable', 'post held'])('recognises the problem %s', line => {
  expect(isProblem(`2026-12-12T09:08:07Z ${line}`)).toBe(true)
})
it.each(['serve start', 'install kept installed="0.3.0"', 'room offer', 'room takeoff', 'link unheld', 'install kept note="failed"'])('keeps %s out of problems', line => {
  expect(isProblem(`2026-12-12T09:08:07Z ${line}`)).toBe(false)
})
it('reads log pages and forwards the cursor', async () => {
  const log = { lines: ['serve start'], cursor: 10, more: false, reset: false }
  const fake = fixtureTransport({ log_read: { ok: true, log } })
  expect(await readLog(fake)).toEqual(log); await readLog(fake, 10)
  expect(fake.calls.map(c => c.request)).toEqual([{ limit: 200 }, { after: 10, limit: 200 }])
})
it.each([null, { lines: [1], cursor: 0, more: false, reset: false }, { lines: [], cursor: -1, more: false, reset: false }, { lines: [], cursor: 0, more: 'yes', reset: false }, { lines: [], cursor: 0, more: false }])('rejects unreadable log %j', async log => {
  await expect(readLog(fixtureTransport({ log_read: { ok: true, log } }))).rejects.toMatchObject({ kind: 'unreadable', op: 'log_read' })
})
it.each(['101-log_read_limit_refused', '102-log_read_unreadable'])('preserves the recorded refusal %s', async name => {
  await expect(readLog(fixtureTransport({ log_read: fixture(name) }))).rejects.toMatchObject({ kind: 'refused', message: fixture(name).error })
})
it('does not mistake an error-like string inside a field for an error field', () => {
  expect(isProblem('2026-12-12T09:08:07Z install kept note="an error=x"')).toBe(false)
  expect(isProblem('2026-12-12T09:08:07Z install kept note="an \\" error=x"')).toBe(false)
  expect(isProblem('2026-12-12T09:08:07Z install kept note="fine" error="x"')).toBe(true)
})
