import { expect, it } from 'vitest'
import { authorKind, authorName, authorInitial, authorLabel, authorTone, describeMessage } from '../src/people'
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
it.each([['post', 'juniper · helper: Ready'], ['status_set', 'juniper · helper set Ready'], ['status_clear', 'juniper · helper cleared Ready'], ['other', 'juniper · helper: Ready']])('describes %s in words', (kind, expected) => {
  expect(describeMessage({ kind, author, body: 'Ready' }, 'sam')).toBe(expected)
})

it('shows another human by name initial and hashed tone', () => {
  const other = { kind: 'human', name: 'wren' }
  expect(authorName(other, 'sam')).toBe('wren')
  expect(authorInitial(other, 'sam')).toBe('W')
  expect(authorTone(other, 'sam')).toBe('bg-cyan-lt')
  expect(authorName({ kind: 'helper', name: 'sam' }, 'sam')).toBe('sam')
})
it.each([['sam', 'You'], ['wren', 'wren · person']])('describes human %s using the host person name', (name, expected) => {
  for (const [kind, text] of [['post', `${expected}: Ready`], ['status_set', `${expected} set Ready`], ['status_clear', `${expected} cleared Ready`]]) {
    expect(describeMessage({ kind, author: { kind: 'human', name }, body: 'Ready' }, 'sam')).toBe(text)
  }
})
it('names the kind beside every name but the person\'s own', () => {
  expect(authorKind({ kind: 'human', name: 'sam' }, 'sam')).toBeNull()
  expect(authorKind({ kind: 'human', name: 'wren' }, 'sam')).toBe('person')
  expect(authorKind({ kind: 'helper', name: 'sam' }, 'sam')).toBe('helper')
  expect(authorLabel({ kind: 'human', name: 'sam' }, 'sam')).toBe('You')
  expect(authorLabel({ kind: 'human', name: 'wren' }, 'sam')).toBe('wren · person')
  expect(authorLabel({ kind: 'helper', name: 'sam' }, 'sam')).toBe('sam · helper')
  expect(authorLabel({ kind: 'helper', name: 'You' }, 'sam')).toBe('You · helper')
})
