import { flushPromises, mount } from '@vue/test-utils'
import { afterEach, beforeEach, expect, it, vi } from 'vitest'
import RadioScreen from '../src/RadioScreen.vue'
import { radioTransport } from '../src/transport'
import { fixture, fixtureTransport } from './fake-transport'

const words = { deliberations: 'Panels', deliberation: 'Panel', thisComputer: 'this computer', person: 'sam' }
const id = (letter: string) => letter.repeat(64)
const [home, studio, makers, library, grove] = ['a', 'b', 'c', 'd', 'f'].map(id) as [string, string, string, string, string]
const network = (at: string, name: string, scope: string, extra = {}) => ({ id: at, name, scope, state: 'member', work_together: false, ...extra })
const link = (extra = {}) => ({ entry: id('e'), network: grove, name: 'grove', founder: '7'.repeat(64), agreed: true, counts: true, ...extra })
const incoming = (extra = {}) => ({ own: false, network: grove, name: 'grove', founder: '7'.repeat(64), computer: id('5'), entry: id('e'), to: id('9'), ...extra })
const outgoing = (extra = {}) => ({ own: true, network: library, name: 'library', founder: '7'.repeat(64), computer: id('2'), entry: id('8'), to: id('9'), ...extra })
const networks = [network(home, 'home', 'personal'), network(studio, 'studio', 'internal'), network(library, 'library', 'internal'), network(makers, 'makers', 'external')]
const mounted: ReturnType<typeof mount>[] = []
beforeEach(() => { localStorage.clear(); vi.useFakeTimers() })
afterEach(() => { mounted.splice(0).forEach(w => w.unmount()); vi.useRealTimers() })

/** Radio with these links and asks of studio, which a test may change. */
function radio(state: { links?: unknown[]; asks?: unknown[] } = {}, overrides: Parameters<typeof fixtureTransport>[0] = {}, listed: unknown[] = networks, shared = false) {
  return fixtureTransport({
    network_list: { ok: true, shared, networks: listed },
    computer_list: { ok: true, computers: [] },
    network_participant_list: { ok: true, network_participants: [] },
    network_link_list: request => ({ ok: true, network_links: request?.network === studio ? state.links ?? [] : [], network_link_asks: request?.network === studio ? state.asks ?? [] : [] }),
    network_link_request: { ok: true, confirming: true }, network_link_accept: { ok: true, confirming: true }, network_link_mark: { ok: true, confirming: true },
    network_link_decline: { ok: true, network_links: [], network_link_asks: [] }, network_link_unlink: { ok: true, network_links: [], network_link_asks: [] },
    ...overrides,
  })
}
type Fake = ReturnType<typeof radio>
async function studioPage(fake: Fake) {
  const w = mount(RadioScreen, { props: { words, tab: 'networks' }, global: { provide: { [radioTransport.key as symbol]: fake } } })
  mounted.push(w); await flushPromises()
  await w.findAll('.network-list .list-group-item').find(item => item.text().includes('studio'))!.trigger('click'); await flushPromises()
  return w
}
type Screen = Awaited<ReturnType<typeof studioPage>>
const plain = (text: string) => text.replace(/[\u2068\u2069]/g, '').replace(/\s+/g, ' ')
const card = (w: Screen) => w.findAll('.card').find(item => item.find('.card-title').exists() && item.get('.card-title').text() === 'Linked networks')!
const says = (w: Screen) => plain(card(w).text())
const button = (w: Screen, text: string) => card(w).findAll('button').find(item => item.text() === text)
async function press(w: Screen, text: string) { expect(button(w, text), text).toBeDefined(); await button(w, text)!.trigger('click'); await flushPromises() }
const sent = (fake: Fake, op: string) => fake.calls.filter(call => call.op === op).map(call => call.request)
async function tick(times = 1) { for (let i = 0; i < times; i++) { await vi.advanceTimersByTimeAsync(5000); await flushPromises() } }

it('asks another network of the same kind to link, and says why the others can’t', async () => {
  const state: { links: unknown[]; asks: unknown[] } = { links: [], asks: [] }
  const fake = radio(state)
  const w = await studioPage(fake)
  await press(w, 'Link with another network…')
  const options = card(w).findAll('label.form-check')
  expect(options.map(item => [plain(item.text()), item.get('input').attributes('disabled') !== undefined])).toEqual([
    ['Your computers (personal)', false], ['library (internal)', false], ['makers (external): a private and an external network never link', true]])
  expect(button(w, 'Ask to link')!.attributes('disabled')).toBeDefined()
  await options[1]!.get('input').setValue()
  await press(w, 'Ask to link')
  expect(sent(fake, 'network_link_request')).toEqual([{ network: studio, other: library }])
  expect(says(w)).toContain('Radio asks you about this in its own alert')
  state.asks = [outgoing()]
  await tick()
  expect(says(w)).not.toContain('Radio asks you about this')
  expect(says(w)).toContain('Waiting for the founder of library to agree')
  expect(card(w).find('label.form-check').exists()).toBe(false)
})

it('keeps the choice and what Radio said of it while the links are read again, and lets go of one that no longer fits', async () => {
  const listed = [...networks]
  let answer: Promise<void> | undefined
  const fake = radio({}, {
    network_link_list: async () => { await answer; return { ok: true, network_links: [], network_link_asks: [] } },
    network_link_request: { ok: false, error: "only the network's founder links it with another" },
  }, listed)
  const w = await studioPage(fake)
  await press(w, 'Link with another network…')
  await card(w).findAll('label.form-check')[1]!.get('input').setValue()
  await press(w, 'Ask to link')
  expect(says(w)).toContain('Only the founder of studio can do this')
  // Any network's change has the links read again, and no choice stands meanwhile.
  let done!: () => void
  answer = new Promise(resolve => { done = resolve })
  listed[3] = network(makers, 'makers', 'external', { state: 'left' })
  await tick()
  expect(says(w)).toContain('Loading links…')
  expect(card(w).find('label.form-check').exists()).toBe(false)
  done(); await flushPromises()
  expect((card(w).findAll('label.form-check')[1]!.get('input').element as HTMLInputElement).checked).toBe(true)
  expect(says(w)).toContain('Only the founder of studio can do this')
  listed[2] = network(library, 'library', 'external')
  await tick()
  expect(card(w).find('label.form-check').exists()).toBe(false)
  expect(button(w, 'Link with another network…')).toBeDefined()
})

it('takes no choice over to another personal network', async () => {
  const listed = [...networks]
  const w = mount(RadioScreen, { props: { words, tab: 'networks' }, global: { provide: { [radioTransport.key as symbol]: radio({}, {}, listed) } } })
  mounted.push(w); await flushPromises()
  await press(w, 'Link with another network…')
  await card(w).findAll('label.form-check')[0]!.get('input').setValue()
  expect(button(w, 'Ask to link')!.attributes('disabled')).toBeUndefined()
  listed[0] = network(id('9'), 'cabin', 'personal')
  await tick()
  expect(button(w, 'Ask to link')).toBeUndefined()
  expect(button(w, 'Link with another network…')).toBeDefined()
})

it('reads the links at every poll only while Radio asks', async () => {
  const fake = radio()
  const w = await studioPage(fake)
  const reads = () => sent(fake, 'network_link_list').filter(request => request?.network === studio).length
  const before = reads()
  await tick(2)
  expect(reads()).toBe(before)
  await press(w, 'Link with another network…')
  await card(w).findAll('label.form-check')[0]!.get('input').setValue()
  await press(w, 'Ask to link')
  await tick(2)
  expect(reads()).toBe(before + 2)
  // Nothing tells the screen of a Cancel, so the person can put the note away.
  await card(w).get('[aria-label="Close"]').trigger('click')
  await tick(2)
  expect(reads()).toBe(before + 2)
})

it('says who may link a network when Radio refuses anybody else', async () => {
  const w = await studioPage(radio({}, { network_link_request: { ok: false, error: "only the network's founder links it with another" } }))
  await press(w, 'Link with another network…')
  await card(w).findAll('label.form-check')[0]!.get('input').setValue()
  await press(w, 'Ask to link')
  expect(says(w)).toContain('Only the founder of studio can do this, on the founder\'s own computer.')
  expect(button(w, 'Ask to link')).toBeDefined()
})

it.each([
  [{}, "Radio doesn't know yet whether the ask arrived"],
  [{ delivered: true }, "Their computer has the ask. If they decline, Radio doesn't tell you."],
  [{ delivered: false }, "Their computer refused the ask, and Radio doesn't send it again."],
  [{ delivered: true, why_not: 'other_scope' }, 'you treat one as internal and the other as external'],
])('says how an ask of this computer stands: %j', async (extra, said) => {
  const fake = radio({ asks: [outgoing(extra)] })
  const w = await studioPage(fake)
  expect(says(w)).toContain(said)
  await press(w, 'Cancel the ask')
  expect(sent(fake, 'network_link_unlink')).toEqual([{ network: studio, entry: id('9') }])
})

it('never ends a link in place of an ask that was agreed to meanwhile', async () => {
  const state = { links: [] as unknown[], asks: [outgoing({ delivered: true })] as unknown[] }
  const fake = radio(state)
  const w = await studioPage(fake)
  // The other founder agreed, and the screen hasn't read it yet.
  state.asks = []; state.links = [link({ entry: id('9'), network: library, name: 'library' })]
  await press(w, 'Cancel the ask')
  expect(sent(fake, 'network_link_unlink')).toEqual([])
  expect(says(w)).toContain('linked')
  expect(says(w)).not.toContain('Waiting for the founder')
})

it('asks again, which shows nowhere', async () => {
  const fake = radio({ asks: [outgoing({ delivered: true })] })
  const w = await studioPage(fake)
  await press(w, 'Ask again')
  expect(sent(fake, 'network_link_request')).toEqual([{ network: studio, other: library }])
  await tick()
  expect(says(w)).toContain("This screen can't see what you chose there")
})

it('lets the founder agree to exactly the ask that is shown', async () => {
  const state: { links: unknown[]; asks: unknown[] } = { links: [], asks: [incoming()] }
  const fake = radio(state)
  const w = await studioPage(fake)
  expect(says(w)).toContain('“grove” (ffffffff) asks to link with studio.')
  expect(says(w)).toContain('7777777777777777')
  expect(w.get('.network-list').text()).toContain('asked to link')
  await press(w, 'Agree to link')
  expect(sent(fake, 'network_link_accept')).toEqual([{ network: studio, computer: id('5'), entry: id('e') }])
  expect(says(w)).toContain('Radio asks you about this in its own alert')
  expect(button(w, 'Agree to link')!.attributes('disabled')).toBeDefined()
  state.asks = []; state.links = [link()]
  await tick()
  expect(says(w)).not.toContain('asks to link with')
  expect(says(w)).toContain('linked')
})

it('declines an ask at once', async () => {
  const state = { asks: [incoming()] as unknown[] }
  const fake = radio(state, { network_link_decline: () => { state.asks = []; return { ok: true, network_links: [], network_link_asks: [] } } })
  const w = await studioPage(fake)
  await press(w, 'Decline')
  expect(sent(fake, 'network_link_decline')).toEqual([{ network: studio, computer: id('5'), entry: id('e') }])
  expect(says(w)).not.toContain('asks to link with')
})

it('has the founder say how they treat a network this computer isn’t in before they can agree', async () => {
  const state = { asks: [incoming({ why_not: 'no_mark' })] as unknown[] }
  const fake = radio(state)
  const w = await studioPage(fake)
  expect(button(w, 'Agree to link')).toBeUndefined()
  expect(button(w, 'Decline')).toBeDefined()
  await press(w, 'It is internal')
  expect(sent(fake, 'network_link_mark')).toEqual([{ network: studio, entry: id('e'), scope: 'internal' }])
  expect(says(w)).toContain('Radio asks you about this in its own alert')
  state.asks = [incoming()]
  await tick()
  expect(says(w)).not.toContain('Radio asks you about this')
  expect(button(w, 'Agree to link')).toBeDefined()
})

it('offers the other mark only for a network this computer isn’t in', async () => {
  const w = await studioPage(radio({ links: [link({ counts: false, why_not: 'other_scope' })] }))
  expect(button(w, 'It is internal')).toBeDefined()
  expect(button(w, 'It is external')).toBeUndefined()
  const inside = await studioPage(radio({ links: [link({ network: library, counts: false, why_not: 'other_scope' })] }))
  expect(button(inside, 'It is internal')).toBeUndefined()
})

it('unlinks only after a second click', async () => {
  const state = { links: [link()] as unknown[] }
  const fake = radio(state, { network_link_unlink: () => { state.links = []; return { ok: true, network_links: [], network_link_asks: [] } } })
  const w = await studioPage(fake)
  await press(w, 'Unlink')
  expect(sent(fake, 'network_link_unlink')).toEqual([])
  expect(says(w)).toContain('read only')
  await press(w, 'Keep the link')
  await press(w, 'Unlink')
  await press(w, 'Unlink for everyone')
  expect(sent(fake, 'network_link_unlink')).toEqual([{ network: studio, entry: id('e') }])
  expect(says(w)).toContain('None.')
})

it('drops an answer on links that was on its way when the person unlinked', async () => {
  let finish: (() => void) | undefined
  const state = { links: [link()] as unknown[] }
  let slow = false
  const fake = radio(state, {
    network_link_list: request => {
      const answer = { ok: true, network_links: request?.network === studio ? [...state.links] : [], network_link_asks: [] }
      return slow && request?.network === studio ? new Promise(resolve => { slow = false; finish = () => resolve(answer) }) : answer
    },
    network_link_unlink: () => { state.links = []; return { ok: true, network_links: [], network_link_asks: [] } },
  })
  const w = await studioPage(fake)
  slow = true
  await tick(12)
  expect(finish).toBeDefined()
  await press(w, 'Unlink'); await press(w, 'Unlink for everyone')
  finish!(); await flushPromises()
  expect(says(w)).toContain('None.')
})

it('says that an unanswered step may have been done, and reads the links again', async () => {
  const fake = radio({ links: [link()] }, { network_link_unlink: 'unreachable' })
  const w = await studioPage(fake)
  const before = sent(fake, 'network_link_list').length
  await press(w, 'Unlink'); await press(w, 'Unlink for everyone')
  expect(says(w)).toContain('may have been done or not')
  expect(sent(fake, 'network_link_list').length).toBe(before + 1)
})

it('takes no answer without a question for a yes', async () => {
  const w = await studioPage(radio({ asks: [incoming()] }, { network_link_accept: { ok: true, network_links: [], network_link_asks: [] } }))
  await press(w, 'Agree to link')
  expect(says(w)).toContain("Radio's answer couldn't be read")
})

it('lets a shared computer decline and unlink, and nothing else', async () => {
  const w = await studioPage(radio({ links: [link({ counts: false, agreed: false, why_not: 'shared' })], asks: [incoming({ why_not: 'shared' })] }, {}, networks, true))
  expect(card(w).findAll('button').map(item => item.text())).toEqual(['Decline', 'Unlink'])
})

it('shows no link steps for a network this screen doesn’t know the kind of', async () => {
  const w = await studioPage(radio({}, {}, [network(home, 'home', 'personal'), network(studio, 'studio', 'secret')]))
  expect(button(w, 'Link with another network…')).toBeUndefined()
})

it('reads an ask it can’t make out as an error, never as no ask', async () => {
  const w = await studioPage(radio({ asks: [incoming({ entry: 7 })] }))
  expect(says(w)).toContain("Links can't be shown")
})

const sharedRoom = { id: 'swap', home: 'm-1', title: 'Seed swap', created: 1, last_seq: 0, network: studio, scope: 'internal', shared_with: grove }
async function rooms(answer: () => Record<string, unknown> | 'unreachable') {
  const fake = radio({}, { list_rooms: request => ({ ok: true, rooms: request?.networks ? [sharedRoom] : [] }), network_link_list: answer,
    read: { ok: true, messages: [], room_network: studio, room_scope: 'internal', room_shared_with: grove }, status: { ok: true, lines: [] }, outbox_list: { ok: true, held: [] } })
  const w = mount(RadioScreen, { props: { words, tab: 'rooms' }, global: { provide: { [radioTransport.key as symbol]: fake } } })
  mounted.push(w); await flushPromises()
  const row = w.findAll('.list-group-item').find(item => item.text().includes('Seed swap'))
  await row?.trigger('click'); await flushPromises()
  return { w, fake }
}
it('says that a shared room is read only once the link doesn’t count, and takes writes again once it does', async () => {
  let links: unknown[] = [link({ counts: false, agreed: false, why_not: 'not_agreed' })]
  const { w } = await rooms(() => ({ ok: true, network_links: links, network_link_asks: [] }))
  expect(plain(w.text())).toContain("The link between studio and Network ffffffff doesn't count on this computer now, so this room is read only here.")
  expect(w.find('textarea').exists()).toBe(false)
  links = [link()]
  await tick(12)
  expect(w.find('textarea').exists()).toBe(true)
})
it('keeps the box when the links can’t be read', async () => {
  const { w } = await rooms(() => 'unreachable')
  expect(plain(w.text())).not.toContain('The link between')
  expect(w.find('textarea').exists()).toBe(true)
})

it('gives way to a sentence in a shared deliberation whose link doesn’t count', async () => {
  const fake = radio({}, { list_rooms: request => ({ ok: true, rooms: request?.networks ? [{ ...sharedRoom, last_seq: 3 }] : [] }), network_link_list: { ok: true, network_links: [], network_link_asks: [] },
    read: { ok: true, messages: [], room_network: studio, room_scope: 'internal', room_shared_with: grove }, outbox_list: { ok: true, held: [] }, deliberation_state: { ...fixture('47-deliberation_state'), room_network: studio } })
  const w = mount(RadioScreen, { props: { words, tab: 'deliberations' }, global: { provide: { [radioTransport.key as symbol]: fake } } })
  mounted.push(w); await flushPromises()
  await w.get('.list-group-item').trigger('click'); await flushPromises(); await tick()
  expect(plain(w.text())).toContain('so this room is read only here.')
  expect(w.find('textarea').exists()).toBe(false)
})

it('clears an error once the links read otherwise, and lets the person close one', async () => {
  const state = { asks: [] as unknown[] }
  const w = await studioPage(radio(state, { network_link_request: 'unreachable' }))
  await press(w, 'Link with another network…')
  await card(w).findAll('label.form-check')[1]!.get('input').setValue()
  await press(w, 'Ask to link')
  expect(says(w)).toContain("Radio didn't answer")
  // The person said yes in the alert that still showed.
  state.asks = [outgoing()]
  await tick(12)
  expect(says(w)).toContain('Waiting for the founder of library')
  expect(says(w)).not.toContain("Radio didn't answer")
  await press(w, 'Ask again')
  expect(says(w)).toContain("Radio didn't answer")
  await card(w).get('[aria-label="Close"]').trigger('click')
  expect(says(w)).not.toContain("Radio didn't answer")
})

it('goes back to reading once a minute when a question went unanswered for long', async () => {
  const fake = radio({ asks: [incoming()] })
  const w = await studioPage(fake)
  await press(w, 'Agree to link')
  await tick(121)
  const before = sent(fake, 'network_link_list').filter(request => request?.network === studio).length
  await tick(6)
  expect(sent(fake, 'network_link_list').filter(request => request?.network === studio).length).toBeLessThanOrEqual(before + 1)
})

it('reads no faster for an ask made again, which shows nowhere', async () => {
  const fake = radio({ asks: [outgoing()] })
  const w = await studioPage(fake)
  await press(w, 'Ask again')
  const before = sent(fake, 'network_link_list').length
  await tick(3)
  expect(sent(fake, 'network_link_list')).toHaveLength(before)
})

it('keeps a step on one network off another with the same entry', async () => {
  const both = { ok: true, network_links: [], network_link_asks: [incoming()] }
  const w = await studioPage(radio({}, { network_link_list: both }))
  await press(w, 'Agree to link')
  await w.findAll('.network-list .list-group-item').find(item => item.text().includes('library'))!.trigger('click'); await flushPromises()
  expect(says(w)).toContain('asks to link with library')
  expect(says(w)).not.toContain('Radio asks you about this')
})

it('says of a network only asks from outside, and none from before its scope changed', async () => {
  const w = await studioPage(radio({ asks: [outgoing()] }))
  expect(w.get('.network-list').text()).not.toContain('asked to link')
  let scope = 'internal', slow = false
  const again = await studioPage(radio({}, { network_list: () => ({ ok: true, shared: false, networks: [network(home, 'home', 'personal'), network(studio, 'studio', scope)] }),
    network_link_list: request => slow ? new Promise(() => {}) : { ok: true, network_links: [], network_link_asks: request?.network === studio ? [incoming()] : [] } }))
  expect(says(again)).toContain('asks to link with')
  scope = 'external'; slow = true
  await tick()
  expect(says(again)).not.toContain('asks to link with')
})

it('offers no mark for an ask from a network this computer is in, nor for a link that isn’t agreed', async () => {
  const w = await studioPage(radio({ asks: [incoming({ network: library, why_not: 'no_mark' })], links: [link({ agreed: false, counts: false, why_not: 'no_mark' })] }))
  expect(button(w, 'It is internal')).toBeUndefined()
  await press(w, 'Unlink')
  expect(says(w)).toContain('This takes back the yes of studio')
  expect(button(w, 'Unlink for everyone')).toBeUndefined()
})

it('says of a link only what holds for the room that is open now', async () => {
  let finish!: (answer: Record<string, unknown>) => void
  const other = { ...sharedRoom, id: 'beds', title: 'Raised beds', network: library, shared_with: home }
  const fake = radio({}, { list_rooms: request => ({ ok: true, rooms: request?.networks ? [sharedRoom, other] : [] }),
    network_link_list: request => request?.network === studio ? new Promise(resolve => { finish = resolve }) : { ok: true, network_links: [link({ network: home })], network_link_asks: [] },
    read: request => ({ ok: true, messages: [], room_network: request?.room === 'swap' ? studio : library, room_scope: 'internal', room_shared_with: request?.room === 'swap' ? grove : home }), status: { ok: true, status: [] }, outbox_list: { ok: true, held: [] } })
  const w = mount(RadioScreen, { props: { words, tab: 'rooms' }, global: { provide: { [radioTransport.key as symbol]: fake } } })
  mounted.push(w); await flushPromises()
  const open = async (title: string) => { await w.findAll('.list-group-item').find(item => item.text().includes(title))!.trigger('click'); await flushPromises() }
  await open('Seed swap'); await open('Raised beds')
  finish({ ok: true, network_links: [], network_link_asks: [] }); await flushPromises()
  expect(w.find('textarea').exists()).toBe(true)
})

it('still offers a network whose link the other founder ended', async () => {
  const w = await studioPage(radio({ links: [link({ network: library, name: 'library', agreed: false, counts: false, why_not: 'not_agreed' })] }))
  await press(w, 'Link with another network…')
  expect(card(w).findAll('label.form-check').map(item => plain(item.text()))).toContain('library (internal)')
})

it('offers an external network the mark with which the two may link', async () => {
  const w = await studioPage(radio({ asks: [incoming({ why_not: 'other_scope' })] }, {}, [network(home, 'home', 'personal'), network(studio, 'studio', 'external')]))
  expect(button(w, 'It is external')).toBeDefined()
  expect(button(w, 'It is internal')).toBeUndefined()
})

it('goes by the link with the room’s own other network, and by no answer of the room before', async () => {
  const other = { ...sharedRoom, id: 'beds', title: 'Raised beds', network: library, shared_with: home }
  const fake = radio({}, { list_rooms: request => ({ ok: true, rooms: request?.networks ? [sharedRoom, other] : [] }),
    // Studio links with another network, and not with the one this room is shared with.
    network_link_list: request => request?.network === studio ? { ok: true, network_links: [link({ network: library })], network_link_asks: [] } : new Promise(() => {}),
    read: request => ({ ok: true, messages: [], room_network: request?.room === 'swap' ? studio : library, room_scope: 'internal', room_shared_with: request?.room === 'swap' ? grove : home }), status: { ok: true, status: [] }, outbox_list: { ok: true, held: [] } })
  const w = mount(RadioScreen, { props: { words, tab: 'rooms' }, global: { provide: { [radioTransport.key as symbol]: fake } } })
  mounted.push(w); await flushPromises()
  const open = async (title: string) => { await w.findAll('.list-group-item').find(item => item.text().includes(title))!.trigger('click'); await flushPromises() }
  await open('Seed swap')
  expect(w.find('textarea').exists()).toBe(false)
  await open('Raised beds')
  expect(w.find('textarea').exists()).toBe(true)
})
