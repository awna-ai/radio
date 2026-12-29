import { expect, it } from 'vitest'
import { lastBlock, parseTurn, groupRounds } from '../src/panels'
import { readPanel, type Message, type PanelState } from '../src/rooms'
import { fixture, fixtureTransport } from './fake-transport'
const block = (value: string, fence = '```') => `${fence}deliberation\n${value}\n${fence}`
const body = block('position: propose\nitems: ["oak", "elm"]\nobjections: "too shady"')
const panel = (extra = {}): PanelState => ({ ...fixture('47-deliberation_state').deliberation, expired: false, turns: [], ...extra })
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
it('cleans escaped hidden characters in decoded values as the room does', () => {
  const turn = parseTurn(block('position: propose\nitems: ["o\\u00adak", "\\u202eelm", "a\\u0007b", "f\\udb40\\udd00ern\\u034f"]\ndraft: "Plant\\u200btrees \\u2028"\nobjections: "too\\udb40\\udc41 shady"'))
  expect(turn?.items).toEqual(['o ak', 'elm', 'a b', 'f ern'])
  expect(turn?.draft).toBe('Plant trees')
  expect(turn?.objections).toBe('too  shady')
  expect(parseTurn(block('position: propose\ndraft: "a\\nb\\tc"'))?.draft).toBe('a\nb\tc')
  expect(parseTurn(block('position: propose\nitems: ["caf\\u00e9"]'))?.items).toEqual(['café'])
})
it('takes a block with an unknown or a repeated key as no block, as Radio does', () => {
  for (const extra of ['note: "read me"', 'position: agree', 'items: ["ash"]']) expect(parseTurn(block(`position: propose\nitems: ["oak"]\n${extra}`)), extra).toBeNull()
})
it('keeps what a turn says beside the parts of its block', () => {
  const turn = parseTurn(`First.\n${block('position: agree\nagree_with: "\\u202ejuniper.r1"\nratings: {"moss": 10, "\\u202efern": 0}')}\nLast.\n\`\`\`deliberation\nunfinished`)
  expect(turn).toEqual({ text: 'First.', position: 'agree', agreeWith: 'juniper.r1', ratings: [['moss', 10], ['fern', 0]], after: 'Last.\n```deliberation\nunfinished' })
  expect(parseTurn(`${body}\n \n`)).not.toHaveProperty('after')
  for (const ratings of ['7', '[7]', '{"fern": "7"}', '{"fern": 1.5}', '{"fern": 11}', '{"fern": -1}']) expect(parseTurn(block(`position: agree\nratings: ${ratings}`)), ratings).toBeNull()
})
it('groups counted turns and puts interjections and notes in their current round', () => {
  const groups = groupRounds([message('juniper', 1), message('sam', 2, { author: { kind: 'human', name: 'sam' } }), message('wren', 3), message('fern', 4, { body: 'no block' }), message('fern', 5), message('juniper', 6), message('fern', 7)], panel({ round: 2, outcome: 'agreed', turns: [{round: 1, seqs: [1, 5]}, {round: 2, seqs: [6, 7]}] }))
  expect(groups.map(g => g.label)).toEqual(['Round 1 · everyone posted', 'Round 2 · everyone posted'])
  expect(groups[0].entries.map(e => e.kind)).toEqual(['turn', 'interjection', 'note', 'note', 'turn'])
  expect(groups[1].entries.map(e => e.kind)).toEqual(['turn', 'turn'])
})
it('numbers an open partial round and appends an empty waiting round', () => {
  const turns = [message('juniper', 1), message('fern', 2)]
  expect(groupRounds([...turns, message('juniper', 3)], panel({ round: 1, turns: [{round: 1, seqs: [1, 2]}, {round: 2, seqs: [3]}] })).map(g => g.label)).toEqual(['Round 1 · everyone posted', 'Round 2 · in progress'])
  expect(groupRounds(turns, panel({ round: 1, posted: [], turns: [{round: 1, seqs: [1, 2]}] })).map(g => g.label)).toEqual(['Round 1 · everyone posted', 'Round 2 · in progress'])
})
it('numbers closed rounds and keeps later notes in the last round', () => {
  const groups = groupRounds([message('juniper', 1), message('fern', 2), message('juniper', 3)], panel({ round: 1, outcome: 'agreed', turns: [{round: 1, seqs: [1, 2]}] }))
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
  const groups = groupRounds([message('juniper', 1), message('fern', 2), post], panel({ round: 1, posted: [], turns: [{round: 1, seqs: [1, 2]}] }))
  expect(groups.map(g => g.label)).toEqual(['Round 1 · everyone posted', 'Round 2 · in progress'])
  expect(groups.map(g => g.entries.map(e => e.message.seq))).toEqual([[1, 2], [3]])
})
it('keeps an interjection when the time box ends before any turn', () => {
  const post = message('sam', 1, { author: { kind: 'human', name: 'sam' }, body: 'Plant trees' })
  const groups = groupRounds([post], panel({ round: 0, posted: [], expired: true }))
  expect(groups.map(g => g.number)).toEqual([1])
  expect(groups[0].label).toBe('Round 1 · 0 of 2 posted')
  expect(groups[0].entries[0].message).toEqual(post)
})
it('labels a closed round with only one seat posted', () => {
  expect(groupRounds([message('juniper', 1)], panel({ round: 2, outcome: 'deadlock', turns: [{round: 2, seqs: [1]}] }))[0].label).toBe('Round 2 · 1 of 2 posted')
})
it('carries a post between rounds before the next turn', () => {
  const post = message('sam', 3, { author: { kind: 'human', name: 'sam' }, body: 'H' })
  const groups = groupRounds([message('juniper', 1), message('fern', 2), post, message('juniper', 4)], panel({ round: 1, posted: [{ kind: 'helper', name: 'juniper' }], turns: [{round: 1, seqs: [1, 2]}, {round: 2, seqs: [4]}] }))
  expect(groups.map(g => g.label)).toEqual(['Round 1 · everyone posted', 'Round 2 · in progress'])
  expect(groups.map(g => g.entries.map(e => e.message.seq))).toEqual([[1, 2], [3, 4]])
})
it('counts distinct seats in a counted complete round', () => {
  const groups = groupRounds([message('juniper', 1), message('fern', 2), message('juniper', 3), message('fern', 4)], panel({ round: 1, outcome: 'agreed', turns: [{round: 1, seqs: [1, 2]}] }))
  expect(groups.map(g => g.label)).toEqual(['Round 1 · everyone posted'])
})
it('counts a repeated seat once in a counted partial round', () => {
  const groups = groupRounds([message('juniper', 1), message('juniper', 2), message('juniper', 3)], panel({ round: 0, outcome: 'deadlock', turns: [{round: 1, seqs: [1]}] }))
  expect(groups.map(g => g.label)).toEqual(['Round 1 · 1 of 2 posted'])
})

it('uses counted rounds across an early step and leaves quoted blocks as notes', () => {
  const groups = groupRounds([message('juniper', 1), message('fern', 2), message('wren', 3), message('wren', 4)], panel({ round: 1, seats: ['juniper', 'fern', 'wren'].map(name => ({kind: 'helper', name})), turns: [{ round: 1, seqs: [1, 2] }, { round: 2, seqs: [4] }] }))
  expect(groups.map(g => g.entries.map(e => [e.message.seq, e.kind]))).toEqual([[[1, 'turn'], [2, 'turn']], [[3, 'note'], [4, 'turn']]])
})

it('reads deadlines and counted rounds and defaults old views to no turns', async () => {
  const answer = fixture('47-deliberation_state')
  Object.assign(answer.deliberation, { time_box_ends: 4040, turns: [{ round: 2, seqs: [3, 5] }] })
  expect(await readPanel(fixtureTransport({ deliberation_state: answer }), 'council')).toMatchObject({ timeBoxEnds: 4040, turns: [{ round: 2, seqs: [3, 5] }] })
  delete answer.deliberation.turns
  expect((await readPanel(fixtureTransport({ deliberation_state: answer }), 'council'))?.turns).toEqual([])
})
it.each([{ time_box_ends: Infinity }, { time_box_ends: '4040' }, { turns: {} }, { turns: [null] }, { turns: [{ round: 0, seqs: [] }] }, { turns: [{ round: 1.5, seqs: [] }] }, { turns: [{ round: 1, seqs: [1.5] }] }, { turns: [{ round: 1, seqs: '1' }] }])('rejects unreadable deliberation fields %j', async fields => {
  const answer = fixture('47-deliberation_state'); Object.assign(answer.deliberation, fields)
  await expect(readPanel(fixtureTransport({ deliberation_state: answer }), 'council')).rejects.toMatchObject({ op: 'deliberation_state', kind: 'unreadable' })
})

it('keeps an unreadable counted body as a note and shows only Radio rounds', () => {
  const groups = groupRounds([message('juniper', 10, { body: 'unreadable' })], panel({ round: 3, turns: [{ round: 2, seqs: [10] }] }))
  expect(groups.map(g => g.number)).toEqual([2, 4])
  expect(groups[0].entries[0].kind).toBe('note')
})

it('keeps a trailing interjection with the still open counted round', () => {
  const groups = groupRounds([message('juniper', 1), message('sam', 2, { author: { kind: 'human', name: 'sam' } })], panel({ round: 0, turns: [{ round: 1, seqs: [1] }] }))
  expect(groups.map(g => g.number)).toEqual([1])
  expect(groups[0].entries.map(e => [e.message.seq, e.kind])).toEqual([[1, 'turn'], [2, 'interjection']])
})
it('keeps a post between the turns of a stepped round in that round', () => {
  const groups = groupRounds([message('juniper', 1), message('sam', 2, { author: { kind: 'human', name: 'sam' } }), message('fern', 3)], panel({ round: 1, turns: [{ round: 1, seqs: [1, 3] }] }))
  expect(groups.map(g => g.entries.map(e => e.message.seq))).toEqual([[1, 2, 3], []])
})
it('puts a post before any counted turn in round one', () => {
  const groups = groupRounds([message('sam', 1, { author: { kind: 'human', name: 'sam' } }), message('juniper', 2)], panel({ round: 1, turns: [{ round: 1, seqs: [2] }] }))
  expect(groups.map(g => g.entries.map(e => e.message.seq))).toEqual([[1, 2], []])
})
it('labels counted rounds even when their messages are no longer loaded', () => {
  const groups = groupRounds([], panel({ round: 1, turns: [{ round: 1, seqs: [1, 2] }] }))
  expect(groups.map(g => g.label)).toEqual(['Round 1 · everyone posted', 'Round 2 · in progress'])
})
it.each([
  { round: Number.MAX_SAFE_INTEGER + 1 },
  { turns: [{ round: Number.MAX_SAFE_INTEGER + 1, seqs: [] }] },
  { turns: [{ round: 1, seqs: [Number.MAX_SAFE_INTEGER + 1] }] },
  { turns: [{ round: 1, seqs: [-1] }] },
  { turns: Array.from({ length: 51 }, (_, i) => ({ round: i + 1, seqs: [i + 1] })) },
  { turns: [{ round: 1, seqs: Array.from({ length: 25 }, (_, i) => i + 1) }] },
])('rejects unsafe or oversized counted rounds %j', async fields => {
  const answer = fixture('47-deliberation_state'); Object.assign(answer.deliberation, fields)
  await expect(readPanel(fixtureTransport({ deliberation_state: answer }), 'council')).rejects.toMatchObject({ op: 'deliberation_state', kind: 'unreadable' })
})
it('accepts the counted round bounds and safe integer boundary', async () => {
  const turns = Array.from({ length: 50 }, (_, i) => ({ round: i + 1, seqs: Array.from({ length: 24 }, (_, j) => i * 24 + j + 1) }))
  turns[49].seqs[23] = Number.MAX_SAFE_INTEGER
  const answer = fixture('47-deliberation_state'); Object.assign(answer.deliberation, { round: Number.MAX_SAFE_INTEGER, turns })
  expect((await readPanel(fixtureTransport({ deliberation_state: answer }), 'council'))?.turns).toEqual(turns)
})
