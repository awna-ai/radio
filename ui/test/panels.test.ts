import { expect, it } from 'vitest'
import { lastBlock, parseTurn, groupRounds } from '../src/panels'
import type { Message, PanelState } from '../src/rooms'
import { fixture } from './fake-transport'
const block = (value: string, fence = '```') => `${fence}deliberation\n${value}\n${fence}`
const body = block('position: propose\nitems: ["oak", "elm"]\nobjections: "too shady"')
const panel = (extra = {}): PanelState => ({ ...fixture('47-deliberation_state').deliberation, expired: false, ...extra })
const message = (name: string, seq: number, extra = {}): Message => ({ seq, kind: 'post', author: { kind: 'helper', name }, authorHost: 'local', sentAt: 0, body, ...extra })
it('finds the last complete block and respects fences and carriage returns', () => {
  expect(lastBlock(`${block('first')}\n${block('second')}`)).toBe('second')
  expect(lastBlock(block('four', '````'))).toBe('four')
  expect(lastBlock(`${block('first')}\n\`\`\`deliberation\nunfinished`)).toBe('first')
  expect(lastBlock('```deliberation x\nwrong\n```')).toBeNull()
  expect(lastBlock('```deliberation\r\nfirst\r\nsecond\r\n```')).toBe('first\r\nsecond\r')
})
it('reads list text and agree turns and rejects malformed turns', () => {
  expect(parseTurn(`I would plant first.\n${body}`)).toEqual({ text: 'I would plant first.', position: 'propose', items: ['oak', 'elm'], objections: 'too shady' })
  expect(parseTurn(block('position: propose\ndraft: "Plant trees"'))?.draft).toBe('Plant trees')
  expect(parseTurn(block('position: agree\nagree_with: "juniper.r1"'))?.agreeWith).toBe('juniper.r1')
  for (const value of [block('position: wait'), block('position: propose\nitems: ['), 'no block', block('position: agree\nitems: [1]'), block('position: agree\ndraft: {}')]) expect(parseTurn(value)).toBeNull()
})
it('groups repeated seats and puts interjections and notes in their current round', () => {
  const groups = groupRounds([message('juniper', 1), message('sam', 2, { author: { kind: 'human', name: 'sam' } }), message('wren', 3), message('fern', 4, { body: 'no block' }), message('fern', 5), message('juniper', 6), message('fern', 7)], panel({ round: 2, outcome: 'agreed' }))
  expect(groups.map(g => g.label)).toEqual(['Round 1 · everyone posted', 'Round 2 · everyone posted'])
  expect(groups[0].entries.map(e => e.kind)).toEqual(['turn', 'interjection', 'note', 'note', 'turn'])
})
it('numbers an open partial round and appends an empty waiting round', () => {
  const turns = [message('juniper', 1), message('fern', 2)]
  expect(groupRounds([...turns, message('juniper', 3)], panel({ round: 1 })).map(g => g.label)).toEqual(['Round 1 · everyone posted', 'Round 2 · in progress'])
  expect(groupRounds(turns, panel({ round: 1, posted: [] })).map(g => g.label)).toEqual(['Round 1 · everyone posted', 'Round 2 · in progress'])
})
it('numbers closed rounds and preserves entries inferred below one', () => {
  const groups = groupRounds([message('juniper', 1), message('fern', 2), message('juniper', 3)], panel({ round: 1, outcome: 'agreed' }))
  expect(groups.map(g => g.number)).toEqual([1])
  expect(groups[0].entries.map(e => e.message.seq)).toEqual([1, 2, 3])
})

it('keeps a first interjection in the waiting round', () => {
  const post = message('sam', 1, { author: { kind: 'human', name: 'sam' }, body: 'Plant trees' })
  const groups = groupRounds([post], panel({ round: 0, posted: [] }))
  expect(groups.map(g => g.label)).toEqual(['Round 1 · in progress'])
  expect(groups[0].entries.map(e => e.kind)).toEqual(['interjection'])
})
it('moves only trailing messages into the waiting round', () => {
  const post = message('sam', 3, { author: { kind: 'human', name: 'sam' }, body: 'Plant trees' })
  const groups = groupRounds([message('juniper', 1), message('fern', 2), post], panel({ round: 1, posted: [] }))
  expect(groups.map(g => g.label)).toEqual(['Round 1 · everyone posted', 'Round 2 · in progress'])
  expect(groups.map(g => g.entries.map(e => e.message.seq))).toEqual([[1, 2], [3]])
})
it('keeps an interjection when the time box ends before any turn', () => {
  const post = message('sam', 1, { author: { kind: 'human', name: 'sam' }, body: 'Plant trees' })
  const groups = groupRounds([post], panel({ round: 0, posted: [], expired: true }))
  expect(groups.map(g => g.number)).toEqual([1])
  expect(groups[0].entries[0].message).toEqual(post)
})
it('labels a closed round with only one seat posted', () => {
  expect(groupRounds([message('juniper', 1)], panel({ round: 2, outcome: 'deadlock' }))[0].label).toBe('Round 2 · 1 of 2 posted')
})
it('carries a post between rounds before the next turn', () => {
  const post = message('sam', 3, { author: { kind: 'human', name: 'sam' }, body: 'H' })
  const groups = groupRounds([message('juniper', 1), message('fern', 2), post, message('juniper', 4)], panel({ round: 1, posted: [{ kind: 'helper', name: 'juniper' }] }))
  expect(groups.map(g => g.label)).toEqual(['Round 1 · everyone posted', 'Round 2 · in progress'])
  expect(groups.map(g => g.entries.map(e => e.message.seq))).toEqual([[1, 2], [3, 4]])
})
it('counts distinct seats in a merged complete round', () => {
  const groups = groupRounds([message('juniper', 1), message('fern', 2), message('juniper', 3), message('fern', 4)], panel({ round: 1, outcome: 'agreed' }))
  expect(groups.map(g => g.label)).toEqual(['Round 1 · everyone posted'])
})
it('counts a repeated seat once in a merged partial round', () => {
  const groups = groupRounds([message('juniper', 1), message('juniper', 2), message('juniper', 3)], panel({ round: 0, outcome: 'deadlock' }))
  expect(groups.map(g => g.label)).toEqual(['Round 1 · 1 of 2 posted'])
})
