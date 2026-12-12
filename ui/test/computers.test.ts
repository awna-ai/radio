import { expect, it } from 'vitest'
import { readDeliveries, formatSize } from '../src/computers'
import { fixture, fixtureTransport } from './fake-transport'

it('reads the recorded deliveries with the requested cursor and limit', async () => {
  const fake = fixtureTransport()
  expect(await readDeliveries(fake, 'notes', 0)).toEqual(fixture('90-deliveries').deliveries)
  expect(fake.calls).toEqual([{ op: 'deliveries', request: { app: 'notes', after: 0, limit: 500 } }])
})
it.each([{ size: '5' }, { id: -1 }, { name: undefined }])('rejects an unreadable delivery %j', async change => {
  const answer = fixture('90-deliveries'); Object.assign(answer.deliveries[0], change)
  await expect(readDeliveries(fixtureTransport({ deliveries: answer }), 'notes', 0)).rejects.toMatchObject({ op: 'deliveries', kind: 'unreadable' })
})
it.each([[0, '0 B'], [1023, '1023 B'], [1024, '1 KB'], [1536, '2 KB'], [1048575, '1024 KB'], [1048576, '1.0 MB'], [5500000, '5.2 MB']])('formats %i bytes', (size, expected) => {
  expect(formatSize(size as number)).toBe(expected)
})
