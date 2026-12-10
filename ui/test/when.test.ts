import { expect, it } from 'vitest'
import { formatWhen } from '../src/when'
const now = Date.UTC(2026, 10, 20, 12) / 1000
it.each([[Date.UTC(2026, 10, 20, 9, 5), '09:05'], [Date.UTC(2026, 10, 17, 9), 'Tue'], [Date.UTC(2026, 9, 20), '20 Oct']])('formats the local date %i', (milliseconds, expected) => {
  expect(formatWhen(milliseconds / 1000, now, 'en-GB')).toBe(expected)
})
it('uses weekdays through six days ago and dates after that', () => {
  expect(formatWhen(Date.UTC(2026, 10, 14) / 1000, now, 'en-GB')).toBe('Sat')
  expect(formatWhen(Date.UTC(2026, 10, 13) / 1000, now, 'en-GB')).toBe('13 Nov')
  expect(formatWhen(Date.UTC(2026, 10, 22) / 1000, now, 'en-GB')).toBe('22 Nov')
})
