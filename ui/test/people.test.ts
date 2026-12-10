import { expect, it } from 'vitest'
import { authorName, authorInitial, authorTone, describeMessage } from '../src/people'
const author = { kind: 'helper', name: 'juniper' }
it('calls only the named person You', () => {
  expect(authorName({ kind: 'human', name: 'sam' }, 'sam')).toBe('You')
  expect(authorInitial({ kind: 'human', name: 'sam' }, 'sam')).toBe('Y')
  expect(authorTone({ kind: 'human', name: 'sam' }, 'sam')).toBe('bg-yellow-lt')
})
it('uses a member name initial and stable tone', () => {
  expect(authorName(author, 'sam')).toBe('juniper')
  expect(authorInitial(author, 'sam')).toBe('J')
  expect(authorTone(author, 'sam')).toBe('bg-cyan-lt')
})
it.each([['post', 'juniper: Ready'], ['status_set', 'juniper set Ready'], ['status_clear', 'juniper cleared Ready'], ['other', 'juniper: Ready']])('describes %s in words', (kind, expected) => {
  expect(describeMessage({ kind, author, body: 'Ready' }, 'sam')).toBe(expected)
})

it('shows another human by name initial and hashed tone', () => {
  const other = { kind: 'human', name: 'wren' }
  expect(authorName(other, 'sam')).toBe('wren')
  expect(authorInitial(other, 'sam')).toBe('W')
  expect(authorTone(other, 'sam')).toBe('bg-cyan-lt')
  expect(authorName({ kind: 'helper', name: 'sam' }, 'sam')).toBe('sam')
})
it.each([['sam', 'You'], ['wren', 'wren']])('describes human %s using the host person name', (name, expected) => {
  for (const [kind, text] of [['post', `${expected}: Ready`], ['status_set', `${expected} set Ready`], ['status_clear', `${expected} cleared Ready`]]) {
    expect(describeMessage({ kind, author: { kind: 'human', name }, body: 'Ready' }, 'sam')).toBe(text)
  }
})
