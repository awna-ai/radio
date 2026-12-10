import { beforeEach, expect, it } from 'vitest'
import { createSeen, localSeenStore } from '../src/seen'
const rooms = [{ id: 'garden', lastSeq: 4 }, { id: 'test-host', lastSeq: 0 }]
beforeEach(() => localStorage.clear())
it('takes the first list as seen and counts a later room from zero', () => {
  const seen = createSeen(localSeenStore())
  seen.update(rooms)
  expect(seen.unread(rooms[0])).toBe(0)
  seen.update([...rooms, { id: 'council', lastSeq: 3 }])
  expect(seen.unread({ id: 'council', lastSeq: 3 })).toBe(3)
  seen.mark('council', 2)
  expect(seen.unread({ id: 'council', lastSeq: 3 })).toBe(1)
})
it.each(['{', '[]', '{"a":-1}'])('treats damaged storage %s as the first run', value => {
  localStorage.setItem('radio-ui.seen.v1', value)
  const seen = createSeen(localSeenStore())
  seen.update(rooms)
  expect(seen.unread(rooms[0])).toBe(0)
  expect(JSON.parse(localStorage.getItem('radio-ui.seen.v1')!)).toEqual({ garden: 4, 'test-host': 0 })
})
it('drops rooms that disappeared and caps saved maps at a thousand', () => {
  const store = { load: () => ({ gone: 2 }), save: (map: Record<string, number>) => { saved = map } }
  let saved: Record<string, number> = {}
  const seen = createSeen(store)
  seen.update(rooms)
  expect(saved).not.toHaveProperty('gone')
  seen.update(Array.from({ length: 1200 }, (_, i) => ({ id: String(i), lastSeq: 1 })))
  expect(Object.keys(saved)).toHaveLength(1000)
})
it('keeps working in memory when every storage call throws', () => {
  const storage = { getItem() { throw Error() }, setItem() { throw Error() } }
  const seen = createSeen(localSeenStore(storage))
  seen.update(rooms)
  seen.mark('garden', 5)
  expect(seen.unread({ id: 'garden', lastSeq: 6 })).toBe(1)
})
it('treats inherited object property names as room ids', () => {
  localStorage.setItem('radio-ui.seen.v1', '{}')
  const seen = createSeen(localSeenStore())
  const room = { id: 'constructor', lastSeq: 4 }
  seen.update([room])
  expect(seen.unread(room)).toBe(4)
  seen.mark(room.id, 3)
  expect(seen.unread(room)).toBe(1)
})

it('never lowers a saved seen number', () => {
  localStorage.setItem('radio-ui.seen.v1', JSON.stringify({ garden: 4 }))
  const seen = createSeen(localSeenStore())
  seen.update(rooms)
  seen.mark('garden', 2)
  seen.mark('garden', 0)
  expect(seen.unread({ id: 'garden', lastSeq: 5 })).toBe(1)
  expect(JSON.parse(localStorage.getItem('radio-ui.seen.v1')!).garden).toBe(4)
  seen.mark('garden', 5)
  expect(seen.unread({ id: 'garden', lastSeq: 5 })).toBe(0)
  expect(JSON.parse(localStorage.getItem('radio-ui.seen.v1')!).garden).toBe(5)
})
