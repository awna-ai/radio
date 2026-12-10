import { expect, it } from 'vitest'
import { isRoomId, roomIdFrom } from '../src/roomIds'

it.each([
  ['Garden Party!', 'garden-party'], ['Café notes', 'cafe-notes'],
  ['Résumé', 'resume'], ['Crème brûlée', 'creme-brulee'],
  ['  --Plan B--  ', 'plan-b'], ['会議', ''],
])('makes a room id from the title %s', (title, id) => {
  expect(roomIdFrom(title)).toBe(id)
})
it('limits a long title without leaving a trailing dash', () => {
  const id = roomIdFrom('a b '.repeat(25))
  expect(id.length).toBeLessThanOrEqual(64)
  expect(id).toBe('a-b-'.repeat(15) + 'a-b')
  expect(id.endsWith('-')).toBe(false)
})
it.each(['a', 'a.b_c-D9', 'a'.repeat(64)])('accepts the room id %s', id => {
  expect(isRoomId(id)).toBe(true)
})
it.each(['', 'a'.repeat(65), 'a b', 'café', 'a/b'])('refuses the room id %s', id => {
  expect(isRoomId(id)).toBe(false)
})
