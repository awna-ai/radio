import { expect, it } from 'vitest'
import { authorName, authorInitial, authorTone, describeMessage } from '../src/people'
const author = { kind: 'helper', name: 'juniper' }
it('calls every human You', () => {
  expect(authorName({ kind: 'human', name: 'sam' })).toBe('You')
  expect(authorInitial({ kind: 'human', name: 'fern' })).toBe('Y')
  expect(authorTone({ kind: 'human', name: 'sam' })).toBe('bg-yellow-lt')
})
it('uses a member name initial and stable tone', () => {
  expect(authorName(author)).toBe('juniper')
  expect(authorInitial(author)).toBe('J')
  expect(authorTone(author)).toBe('bg-cyan-lt')
})
it.each([['post', 'juniper: Ready'], ['status_set', 'juniper set Ready'], ['status_clear', 'juniper cleared Ready'], ['other', 'juniper: Ready']])('describes %s in words', (kind, expected) => {
  expect(describeMessage({ kind, author, body: 'Ready' })).toBe(expected)
})
