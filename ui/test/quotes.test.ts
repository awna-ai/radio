import { readFileSync } from 'node:fs'
import { join } from 'node:path'
import { mount, flushPromises } from '@vue/test-utils'
import { afterEach, beforeEach, expect, it, vi } from 'vitest'
import RadioScreen from '../src/RadioScreen.vue'
import { readMessages } from '../src/rooms'
import { describeMessage } from '../src/people'
import { inQuotes } from '../src/quotes'
import { radioTransport } from '../src/transport'
import { fixture, fixtureTransport } from './fake-transport'

const words = { deliberations: 'Panels', deliberation: 'Panel', thisComputer: 'this computer', person: 'sam' }
const sentence = 'The person brought in a quote from another network.'
const mounted: ReturnType<typeof mount>[] = []
beforeEach(() => { localStorage.clear(); vi.useFakeTimers(); vi.setSystemTime(1700000000_000) })
afterEach(() => { mounted.splice(0).forEach(w => w.unmount()); vi.useRealTimers() })

/** A quote as `read` answers it to the person. */
function quote(extra: Record<string, unknown> = {}): Record<string, any> {
  return {
    network: 'net-1', network_name: 'Open orchard', scope: 'external', room: 'seed-swap', title: 'Seed swap',
    messages: [
      { seq: 4, author_host: 'm-0a', author: { kind: 'person', name: 'sam' }, sent_at: 1699999000, body: 'Any shade-tolerant greens?', participant: { fingerprint: 'b71e03d9b71e03d9', name: 'ash' } },
      { seq: 5, author_host: 'm-0b', author: { kind: 'helper', name: 'fern' }, sent_at: 1699999060, body: 'Sorrel comes back every spring.', participant: { fingerprint: '19ac77f219ac77f2', name: 'elm', vouched_by: 'a'.repeat(64) } },
    ],
    left_out: 0, assistants_may_read: false, ...extra,
  }
}
function read(parts?: Record<string, unknown>, seq = 1) {
  return { ok: true, messages: [{ seq, kind: 'quote', author_host: 'test-host', author: { kind: 'human', name: 'sam' }, body: sentence, sent_at: 1699999900, ...(parts === undefined ? {} : { quote: parts }) }] }
}
async function screen(overrides: Parameters<typeof fixtureTransport>[0], tab: 'rooms' | 'deliberations' = 'rooms') {
  const fake = fixtureTransport({ list_rooms: fixture('08-list_rooms'), deliberation_state: fixture('52-deliberation_state_plain_room'), ...overrides })
  const w = mount(RadioScreen, { props: { words, tab }, global: { provide: { [radioTransport.key as symbol]: fake } } })
  mounted.push(w); await flushPromises()
  return w
}
const shown = async (parts?: Record<string, unknown>) => (await screen({ read: read(parts) })).get('.chat-bubble')
const badges = (w: { findAll(selector: string): { text(): string }[] }) => w.findAll('.badge').map(badge => badge.text())

it('reads as the person, who alone gets a quote’s parts', async () => {
  const fake = fixtureTransport({ read: read(quote({ note: 'For the north bed' })) })
  expect(await readMessages(fake, 'garden', 'sam', { since: 4 })).toEqual([{
    seq: 1, kind: 'quote', authorHost: 'test-host', author: { kind: 'human', name: 'sam' }, body: sentence, sentAt: 1699999900,
    quote: {
      networkName: 'Open orchard', network: 'net-1', scope: 'external', room: 'seed-swap', title: 'Seed swap', leftOut: 0, note: 'For the north bed', assistantsMayRead: false,
      messages: [
        { seq: 4, authorHost: 'm-0a', author: { kind: 'person', name: 'sam' }, sentAt: 1699999000, body: 'Any shade-tolerant greens?', participant: { fingerprint: 'b71e03d9b71e03d9', name: 'ash', vouched: false, duplicateName: false } },
        { seq: 5, authorHost: 'm-0b', author: { kind: 'helper', name: 'fern' }, sentAt: 1699999060, body: 'Sorrel comes back every spring.', participant: { fingerprint: '19ac77f219ac77f2', name: 'elm', vouched: true, duplicateName: false } },
      ],
    },
  }])
  expect(fake.calls).toEqual([{ op: 'read', request: { room: 'garden', reader: { kind: 'human', name: 'sam' }, since: 4 } }])
})
it.each(['not a request', 'a shared computer has no members of its own', 'not allowed'])('reads without a reader when that is refused with %s', async error => {
  const older = fixtureTransport({ read: request => request?.reader ? { ok: false, error } : fixture('09-read') })
  expect(await readMessages(older, 'garden', 'sam', { limit: 1 })).toMatchObject([{ kind: 'status_set' }])
  expect(older.calls.map(call => call.request)).toEqual([{ room: 'garden', reader: { kind: 'human', name: 'sam' }, limit: 1 }, { room: 'garden', limit: 1 }])
})
it('passes on what the read without a reader answers, and asks once when Radio is not there', async () => {
  const refusing = fixtureTransport({ read: { ok: false, error: 'no such room' } })
  await expect(readMessages(refusing, 'garden', 'sam')).rejects.toMatchObject({ kind: 'refused', message: 'no such room' })
  const stopped = fixtureTransport({ read: 'unreachable' })
  await expect(readMessages(stopped, 'garden', 'sam')).rejects.toMatchObject({ kind: 'unreachable' })
  expect(stopped.calls).toHaveLength(1)
})
it.each([
  ['network', 1], ['network_name', 1], ['scope', undefined], ['room', undefined], ['title', undefined], ['left_out', -1], ['left_out', 0.5], ['note', 1], ['assistants_may_read', 'true'], ['messages', undefined],
])('reads a quote whose %s is %s without its parts, so the room still shows', async (field, value) => {
  const [message] = await readMessages(fixtureTransport({ read: read(quote({ [field]: value })) }), 'garden', 'sam')
  expect(message).toMatchObject({ kind: 'quote', body: sentence }); expect(message).not.toHaveProperty('quote')
})
it.each([
  ['seq', 1.5], ['seq', -1], ['author_host', undefined], ['author', { kind: 'helper' }], ['author', { name: 'fern' }], ['sent_at', '1'], ['body', undefined], ['participant', {}],
  ['participant', { fingerprint: 'b71e', name: 1 }], ['participant', { fingerprint: 'b71e', vouched_by: 1 }], ['participant', { fingerprint: 'b71e', duplicate_name: 'true' }],
])('reads a quote without its parts when a message’s %s is %o', async (field, value) => {
  const parts = quote(); parts.messages[0][field] = value
  const [message] = await readMessages(fixtureTransport({ read: read(parts) }), 'garden', 'sam')
  expect(message).toMatchObject({ kind: 'quote', body: sentence }); expect(message).not.toHaveProperty('quote')
})

it('draws a quote for people only as a message of its own, with its parts', async () => {
  const w = await screen({ read: read(quote({ note: 'For the north bed', left_out: 1 })) })
  const bubble = w.get('.chat-bubble')
  expect(bubble.classes()).not.toContain('chat-bubble-me')
  expect(bubble.get('.chat-bubble-author').text()).toBe('You brought in 2 messages')
  expect(bubble.get('.chat-bubble-title').findAll('.badge').map(badge => badge.text())).toEqual(['External', 'people only'])
  expect(bubble.get('.chat-bubble-body > p').text()).toBe('For the north bed')
  const quoted = bubble.findAll('blockquote')
  expect(quoted.map(one => one.get('p').text())).toEqual(['Any shade-tolerant greens?', 'Sorrel comes back every spring.'])
  const time = (at: number) => new Date(at * 1000).toLocaleTimeString(undefined, { hour: '2-digit', minute: '2-digit', hourCycle: 'h23' })
  expect(quoted[0]!.get('footer').text()).toMatch(new RegExp(`^“sam” · person, ${time(1699999000)}`))
  expect(quoted[1]!.get('footer').text()).toMatch(new RegExp(`^“fern” · “helper”, ${time(1699999060)}`))
  expect(badges(quoted[0]!)).toEqual(['b71e03d9b71e03d9', 'unverified'])
  expect(badges(quoted[1]!)).toEqual(['19ac77f219ac77f2', 'vouched for'])
  expect(quoted[0]!.text()).toContain('from “ash”'); expect(quoted[1]!.text()).toContain('from “elm”')
  expect(bubble.text()).toContain('From Open orchard, room “Seed swap”')
  expect(bubble.get('.chat-bubble-body').element.lastElementChild!.textContent).toBe('1 message between them left out')
  expect(bubble.text()).not.toContain(sentence); expect(bubble.text()).not.toContain('A proposal'); expect(bubble.text()).not.toContain('last turn')
  expect(w.find('.chat .text-center').exists()).toBe(false)
  expect(w.findAll('.list-group-item').find(item => item.text().includes('Garden'))!.text()).toContain('You brought in 2 messages')
})
it('says when assistants may read a quote', async () => {
  const bubble = await shown(quote({ assistants_may_read: true, scope: 'internal' }))
  expect(bubble.get('.chat-bubble-title').findAll('.badge').map(badge => badge.text())).toEqual(['Internal', 'assistants may read'])
  expect(bubble.findAll('blockquote')).toHaveLength(2)
  expect(bubble.text()).toContain('From Open orchard, room “Seed swap”')
  expect(bubble.text()).not.toContain('left out')
})
it('calls one message a quote, and counts what was left out', async () => {
  const parts = quote({ left_out: 3 }); parts.messages.pop()
  const bubble = await shown(parts)
  expect(bubble.get('.chat-bubble-author').text()).toBe('You brought in a quote')
  expect(bubble.text()).toContain('3 messages between them left out')
})
it('names a network by its id once its record is gone, and a computer only by what Radio knows', async () => {
  const parts = quote({ scope: 'unknown', title: '' }); delete parts.network_name
  parts.messages[0].participant = { fingerprint: 'b71e03d9b71e03d9' }
  delete parts.messages[1].participant
  const bubble = await shown(parts)
  expect(badges(bubble)[0]).toBe('unknown network')
  expect(bubble.text()).toContain('From net-1, room “seed-swap”')
  const [unnamed, unknown] = bubble.findAll('blockquote')
  expect(unnamed!.get('footer').text()).toContain('from a computer with no name')
  expect(badges(unnamed!)).toEqual(['b71e03d9b71e03d9'])
  expect(unknown!.get('footer').text()).toContain('from a computer that calls itself “m-0b”')
  expect(badges(unknown!)).toEqual(['unverified'])
})
it('marks a name that another computer uses too', async () => {
  const parts = quote(); parts.messages[1].participant.duplicate_name = true
  const bubble = await shown(parts)
  expect(badges(bubble.findAll('blockquote')[1]!)).toEqual(['19ac77f219ac77f2', 'vouched for', 'name used by another computer too'])
})
it('never calls the writer of a quoted message You, and keeps every name and text plain', async () => {
  const parts = quote({ network_name: '<b>n</b>', title: '<b>t</b>', note: '<b>o</b>' })
  Object.assign(parts.messages[0], { author: { kind: 'human', name: 'sam' }, body: '<b>x</b>' })
  parts.messages[1].author.name = '<b>a</b>'; parts.messages[1].participant.name = '<b>p</b>'
  const bubble = await shown(parts)
  expect(bubble.find('b').exists()).toBe(false)
  for (const text of ['<b>n</b>', '<b>t</b>', '<b>o</b>', '<b>x</b>', '<b>a</b>', '<b>p</b>']) expect(bubble.text()).toContain(text)
  expect(bubble.findAll('footer').every(footer => !footer.text().includes('You'))).toBe(true)
  expect(bubble.findAll('bdi').map(name => name.text())).toEqual(['“sam”', '“ash”', '“<b>a</b>”', '“<b>p</b>”', '<b>n</b>', '“<b>t</b>”'])
})
it.each(['internal', 'external'])('keeps a name inside its quotes, and tells the person here from one elsewhere, in an %s network', async scope => {
  const parts = quote({ scope, title: 'Seed swap”, home "x"' })
  parts.messages[0].author = { kind: 'human', name: 'sam' }; parts.messages[1].author.name = 'You'
  parts.messages[1].participant.name = 'elm” (vouched for)'
  const bubble = await shown(parts)
  const [here, there] = bubble.findAll('footer')
  expect(here!.text()).toMatch(/^“sam” · person at this computer, /)
  expect(there!.text()).toMatch(/^“You” · “helper”, /)
  expect(there!.text()).toContain('from “elm\' (vouched for)”')
  expect(bubble.text()).toContain('room “Seed swap\', home \'x\'”')
})
it('says a person is at this computer only where Radio knows it', async () => {
  const parts = quote({ scope: 'unknown' })
  parts.messages[0].author = { kind: 'human', name: 'sam' }; parts.messages[1].author.kind = 'person-at-this-computer'
  const [other, app] = (await shown(parts)).findAll('footer')
  expect(other!.text()).toMatch(/^“sam” · person, /)
  expect(app!.text()).toMatch(/^“fern” · “person-at-this-computer”, /)
})
it('takes every mark the daemon takes for a double quote out of a name', () => {
  const source = readFileSync(join(process.cwd(), '../crates/radio/src/server.rs'), 'utf8')
  const list = /const DOUBLE_QUOTES: &\[char\] = &\[(.*?)\];/s.exec(source)![1]!
  const marks = [...list.matchAll(/'(?:\\u\{([0-9A-F]+)\}|(.))'/gu)].map(([, code, mark]) => code ? String.fromCodePoint(parseInt(code, 16)) : mark!)
  expect(marks).toHaveLength(list.split(',').length - 1); expect(marks).toContain('”')
  for (const mark of marks) expect(inQuotes(`a${mark}b`), mark).toBe("“a'b”")
})
it('keeps the lines of a fenced text that came without parts', async () => {
  const answer = read(); answer.messages[0]!.body = 'Said by Radio\n\n> <b>one</b>\n> two'
  const body = (await screen({ read: answer })).get('.chat-bubble-body')
  expect(body.findAll('div').map(line => line.element.textContent)).toEqual(['Said by Radio', '\u00a0', '> <b>one</b>', '> two'])
})
/** What a deliberation came to, as a quote of its result carries it. `fern` and `sam` took a turn; `oak` did not. */
function result(extra: Record<string, unknown> = {}): Record<string, unknown> {
  const seat = (name: string) => ({ kind: 'helper', name, network: 'net-1' })
  return { outcome: 'agreed', rounds: 2, answer: ['Sorrel', 'Chard'], authors: [seat('sam'), seat('fern'), seat('oak')], ...extra }
}
const cameTo = (bubble: { get(selector: string): { text(): string } }) => bubble.get('.chat-bubble-body > p').text()

it('reads what a quoted deliberation came to', async () => {
  const [agreed] = await readMessages(fixtureTransport({ read: read(quote({ result: result({ holdouts: ['fern'] }) })) }), 'garden', 'sam')
  expect(agreed!.quote!.result).toEqual({ outcome: 'agreed', rounds: 2, answer: ['Sorrel', 'Chard'], holdouts: ['fern'], seats: ['sam', 'fern', 'oak'] })
  const open = result({ outcome: 'open' }); delete open.answer
  const [none] = await readMessages(fixtureTransport({ read: read(quote({ result: open })) }), 'garden', 'sam')
  expect(none!.quote!.result).toEqual({ outcome: 'open', rounds: 2, holdouts: [], seats: ['sam', 'fern', 'oak'] })
  const [plain] = await readMessages(fixtureTransport({ read: read(quote()) }), 'garden', 'sam')
  expect(plain!.quote).not.toHaveProperty('result')
})
it.each([
  ['outcome', undefined], ['rounds', -1], ['rounds', '2'], ['answer', 1], ['answer', null], ['answer', ['Sorrel', 1]], ['holdouts', 'fern'], ['holdouts', [1]],
  ['outcome', 'open'], ['outcome', 'deadlock'], ['authors', undefined], ['authors', [{ kind: 'helper' }]], ['authors', ['fern']],
])('reads a quote without its parts when its result’s %s is %o, so nobody misses a part unseen', async (field, value) => {
  const [message] = await readMessages(fixtureTransport({ read: read(quote({ result: result({ [field]: value }) })) }), 'garden', 'sam')
  expect(message).toMatchObject({ kind: 'quote', body: sentence }); expect(message).not.toHaveProperty('quote')
})
it('reads a quote without its parts when its result has neither an outcome nor an answer', async () => {
  const [message] = await readMessages(fixtureTransport({ read: read(quote({ result: result({ outcome: undefined, answer: undefined }) })) }), 'garden', 'sam')
  expect(message).toMatchObject({ kind: 'quote', body: sentence }); expect(message).not.toHaveProperty('quote')
})
it('names a seat with no turn, though one that shares its name took one', async () => {
  // Brought into a network's room, seats Radio may not name there are all called person.
  const person = { kind: 'person', name: 'person' }
  const parts = quote({ result: result({ authors: [person, person, { kind: 'helper', name: 'fern' }], holdouts: ['person', 'person'] }) })
  parts.messages[0].author = person
  const said = (await shown(parts)).get('.chat-bubble-body').text().replace(/\s+/g, ' ')
  expect(said).toContain('No turn in a finished round: “person”')
  expect(said).toContain('does not count them: “person”, “person”')
})
it('draws a quoted result as a proposal, with its answer, who held out and who took no turn', async () => {
  const w = await screen({ read: read(quote({ note: 'For the north bed', result: result({ holdouts: ['fern'] }) })) })
  const bubble = w.get('.chat-bubble')
  expect(bubble.get('.chat-bubble-author').text()).toBe('You brought in a result')
  expect(w.findAll('.list-group-item').find(item => item.text().includes('Garden'))!.text()).toContain('You brought in a result')
  const said = bubble.get('.chat-bubble-body')
  expect(said.findAll(':scope > *').map(part => part.text().replace(/\s+/g, ' ')).slice(0, 7)).toEqual([
    'For the north bed',
    'A proposal, not a decision. Agreed after 2 rounds.',
    'Held out, so an agreement does not count them: “fern”',
    'No turn in a finished round: “oak”',
    'Answer', 'SorrelChard',
    'Each seat\'s last turn in a finished round',
  ])
  expect(said.findAll('blockquote li').map(item => item.text())).toEqual(['Sorrel', 'Chard'])
  expect(said.findAll('blockquote > p').map(turn => turn.text())).toEqual(['Any shade-tolerant greens?', 'Sorrel comes back every spring.'])
  expect(said.findAll('blockquote footer')).toHaveLength(2)
  expect(said.text()).toContain('From Open orchard, room “Seed swap”')
})
it('draws an answer that is a text, and only what a result has', async () => {
  const parts = quote({ result: result({ rounds: 1, answer: 'Sorrel, under the oak', authors: [{ kind: 'person', name: 'sam', network: 'net-1' }, { kind: 'helper', name: 'fern', network: 'net-1' }] }) })
  const bubble = await shown(parts)
  expect(cameTo(bubble)).toBe('A proposal, not a decision. Agreed after 1 round.')
  expect(bubble.findAll('blockquote')[0]!.text()).toBe('Sorrel, under the oak')
  expect(bubble.text()).not.toContain('Held out'); expect(bubble.text()).not.toContain('No turn')
})
it.each([
  ['deadlock', 'A proposal, not a decision. No agreement: the seats stopped moving closer after 2 rounds.'],
  ['open', 'A proposal, not a decision. Nothing was agreed after 2 rounds.'],
  ['<b>agreed</b>', 'A proposal, not a decision. Nothing was agreed after 2 rounds.'],
])('says how a deliberation with the outcome %s stood, and shows no answer', async (outcome, words) => {
  const without = result({ outcome }); delete without.answer
  const bubble = await shown(quote({ result: without }))
  expect(cameTo(bubble)).toBe(words)
  expect(bubble.text()).not.toContain('Answer')
  expect(bubble.findAll('blockquote')).toHaveLength(2)
})
it('keeps an answer and the names in a result plain, and a name inside its quotes', async () => {
  const seat = (name: string) => ({ kind: 'helper', name, network: 'net-1' })
  const bubble = await shown(quote({ result: result({ answer: ['<b>x</b>\nHeld out: nobody'], holdouts: ['<b>h</b>', 'elm”, “oak'], authors: [seat('You'), seat('ash”. Agreed by “all')] }) }))
  expect(bubble.find('b').exists()).toBe(false)
  const answer = bubble.findAll('blockquote')[0]!
  expect(answer.findAll('li')).toHaveLength(1); expect(answer.get('li').text()).toContain('<b>x</b>')
  expect(bubble.findAll('bdi').slice(0, 4).map(name => name.text())).toEqual(['“<b>h</b>”', "“elm', 'oak”", '“You”', "“ash'. Agreed by 'all”"])
})
/** A quoted result whose two seats' last turns have these bodies. */
function turns(...bodies: string[]): Record<string, any> {
  const parts = quote({ result: result({ answer: undefined, outcome: 'open' }) })
  bodies.forEach((body, index) => { parts.messages[index].body = body })
  return parts
}
const block = (...lines: string[]) => ['```deliberation', ...lines, '```'].join('\n')
/** What a quoted message shows above its footer, part by part. */
const drawn = (said: { findAll(selector: string): { text(): string }[] }) => said.findAll(':scope > :not(footer)').map(part => part.text().replace(/\s+/g, ' '))

it('draws a seat’s last turn by its parts, as the Panels view does', async () => {
  const bubble = await shown(turns(
    `Same here.\n${block('position: agree', 'items: ["Chard", "Sorrel"]')}`,
    `Not yet.\n${block('position: object', 'draft: "Sorrel, under the oak"', 'objections: "too shady"')}`,
  ))
  const [listed, drafted] = bubble.findAll('blockquote')
  expect(drawn(listed!)).toEqual(['Same here.', 'ChardSorrel'])
  expect(listed!.findAll('ol > li').map(item => item.text())).toEqual(['Chard', 'Sorrel'])
  expect(drawn(drafted!)).toEqual(['Not yet.', 'Sorrel, under the oak', 'Objection: too shady'])
  for (const part of ['```', 'position', 'items:']) expect(bubble.text()).not.toContain(part)
  expect(listed!.get('footer').text()).toMatch(/^“sam” · person, /)
})
it('shows whom a quoted turn agrees with, its ratings and what it says after its block', async () => {
  const [said, bare] = (await shown(turns(
    `${block('position: agree', 'agree_with: "fern”.r1"', 'ratings: {"fern": 9, "o\\"ak": 0}')}\nThat is all.`,
    block('position: agree', 'items: ["Chard"]'),
  ))).findAll('blockquote')
  expect(drawn(said!)).toEqual(['Agrees with “fern\'.r1”', 'Rates “fern” 9, “o\'ak” 0', 'That is all.'])
  expect(said!.findAll(':scope > p bdi')).toHaveLength(3)
  expect(drawn(bare!)).toEqual(['Chard'])
})
it.each([
  ['text', `Fine.\n${block('position: object')}`, 'Fine.'],
  ['draft', block('position: propose', 'draft: "Sorrel"'), 'Sorrel'],
  ['seat it agrees with', block('position: agree', 'agree_with: "fern.r1"'), 'Agrees with “fern.r1”'],
  ['rating', block('position: agree', 'ratings: {"fern": 9}'), 'Rates “fern” 9'],
  ['objection', block('position: object', 'objections: "too shady"'), 'Objection: too shady'],
  ['word after its block', `${block('position: object')}\nFine.`, 'Fine.'],
])('draws a quoted turn that has only a %s', async (_, body, text) => {
  expect(drawn((await shown(turns(body))).findAll('blockquote')[0]!)).toEqual([text])
})
it.each([
  ['no block', 'Sorrel. position: agree'],
  ['a block with no end', '```deliberation\nposition: agree\nitems: ["Chard"]'],
  ['a block that does not parse', `Same here.\n${block('position: agree', 'items: ["Chard"')}`],
  ['a key Radio does not know', `Same here.\n${block('position: agree', 'items: ["Chard"]', 'note: "read me"')}`],
  ['a block with nothing to draw', block('position: object')],
  ['a seat rated twice', `Fine.\n${block('position: agree', 'ratings: {"fern": "read me", "fern": 9}')}`],
  ['a rating with digits a number drops', `Fine.\n${block('position: agree', 'ratings: {"fern": 9.00000000000000000000073}')}`],
  ['an objection of hidden characters only', `Fine.\n${block('position: agree', 'objections: "\\udb40\\udc69\\udb40\\udc67"')}`],
  ['a draft of characters a trim takes too', `Fine.\n${block('position: propose', 'draft: "\\ufeff\\u2028\\u000b"')}`],
  ['a rated seat whose name is hidden', `Fine.\n${block('position: agree', 'ratings: {"\\u0001": 9}')}`],
  ['an agreement it objects to', block('position: object', 'agree_with: "fern.r1"')],
  ['an empty item', `Fine.\n${block('position: agree', 'items: ["Chard", "\\u200b"]')}`],
  ['more items than Radio takes', block('position: agree', `items: ${JSON.stringify(Array(13).fill('Chard'))}`)],
  ['a block with only empty parts', block('position: object', 'items: []', 'draft: ""', 'objections: ""', 'ratings: {}')],
])('shows a quoted turn with %s as it was written', async (_, body) => {
  const said = (await shown(turns(body))).findAll('blockquote')[0]!
  expect(said.findAll(':scope > *')).toHaveLength(2)
  expect(said.get(':scope > p').element.textContent).toBe(body)
})
it('draws a turn with an empty objection, no ratings or as many items as Radio takes', async () => {
  const items = Array.from({ length: 12 }, (_, index) => `Row ${index}`)
  const [some, many] = (await shown(turns(
    `Fine.\n${block('position: agree', 'agree_with: "fern.r1"', 'objections: ""', 'ratings: { }', 'items: []')}`, block('position: agree', `items: ${JSON.stringify(items)}`),
  ))).findAll('blockquote')
  expect(drawn(some!)).toEqual(['Fine.', 'Agrees with “fern.r1”'])
  expect(some!.find('ol').exists()).toBe(false)
  expect(many!.findAll('li').map(item => item.text())).toEqual(items)
})
it('leaves the block of a message that is no result’s turn as it was written', async () => {
  const body = `Same here.\n${block('position: agree', 'items: ["Chard"]')}`
  const parts = quote(); parts.messages[0].body = body
  const said = (await shown(parts)).findAll('blockquote')[0]!
  expect(said.get(':scope > p').element.textContent).toBe(body); expect(said.find('ol').exists()).toBe(false)
})
it('keeps every part of a quoted turn plain, clean and in its own quote block', async () => {
  const w = await shown(turns(`<b>t</b>\n${block('position: agree', 'items: ["<b>i</b>", "o\\u202eak"]', 'draft: "<b>d</b>\\u200b."', 'agree_with: "<b>w</b>\\u202e.r1"', 'objections: "<b>o</b>\\u00ad."', 'ratings: {"<b>r</b>": 1}')}\n<b>a</b>`))
  expect(w.find('b').exists()).toBe(false)
  const [said, next] = w.findAll('blockquote')
  expect(drawn(said!)).toEqual(['<b>t</b>', '<b>i</b>o ak', '<b>d</b> .', 'Agrees with “<b>w</b> .r1”', 'Rates “<b>r</b>” 1', 'Objection: <b>o</b> .', '<b>a</b>'])
  expect(said!.text()).not.toMatch(/[\u00ad\u200b\u202e]/u)
  expect(drawn(next!)).toEqual(['Sorrel comes back every spring.'])
})
it('draws a quoted result in a panel’s conversation too', async () => {
  const rooms = fixture('08-list_rooms'); rooms.rooms = [{ ...rooms.rooms[0], id: 'council', title: 'Council' }]
  const w = await screen({ list_rooms: rooms, deliberation_state: fixture('47-deliberation_state'), read: read(quote({ result: result() }), 2), deliberation_result: fixture('48-deliberation_result_no_round') }, 'deliberations')
  await w.get('.list-group-item').trigger('click'); await flushPromises()
  const card = w.get('.card.card-sm')
  expect(card.text()).toContain('You brought in a result')
  expect(card.text()).toContain('A proposal, not a decision. Agreed after 2 rounds.')
  expect(card.findAll('blockquote li').map(item => item.text())).toEqual(['Sorrel', 'Chard'])
})
it('draws a quote without parts as a message that says what Radio said', async () => {
  const bubble = await shown(undefined)
  expect(bubble.get('.chat-bubble-author').text()).toBe('You brought in a quote')
  expect(bubble.get('.chat-bubble-body').text()).toBe(sentence)
  expect(bubble.find('.badge').exists()).toBe(false)
})
it('draws a quote in a panel’s conversation as a card, not as a note or an interjection', async () => {
  const rooms = fixture('08-list_rooms'); rooms.rooms = [{ ...rooms.rooms[0], id: 'council', title: 'Council' }]
  const w = await screen({ list_rooms: rooms, deliberation_state: fixture('47-deliberation_state'), read: read(quote(), 2), deliberation_result: fixture('48-deliberation_result_no_round') }, 'deliberations')
  await w.get('.list-group-item').trigger('click'); await flushPromises()
  const card = w.get('.card.card-sm')
  expect(card.text()).toContain('You brought in 2 messages')
  expect(badges(card).slice(0, 2)).toEqual(['External', 'people only'])
  expect(card.findAll('blockquote')).toHaveLength(2)
  expect(card.text()).not.toContain('interjected')
  expect(w.text()).not.toContain(sentence)
})
it('describes a quote in a line without its text', () => {
  const message = { kind: 'quote', author: { kind: 'human', name: 'wren' }, body: 'fenced text' }
  expect(describeMessage(message, 'sam')).toBe('wren · person brought in a quote')
})
