import { flushPromises, mount } from '@vue/test-utils'
import { afterEach, beforeEach, expect, it, vi } from 'vitest'
import RadioScreen from '../src/RadioScreen.vue'
import { radioTransport } from '../src/transport'
import { fixtureTransport } from './fake-transport'

const words = { deliberations: 'Panels', deliberation: 'Panel', thisComputer: 'this computer', person: 'sam' }
const id = (letter: string) => letter.repeat(64)
const [home, studio, makers, library] = ['a', 'b', 'c', 'd'].map(id) as [string, string, string, string]
const network = (at: string, name: string, scope: string, extra = {}) => ({ id: at, name, scope, state: 'member', work_together: false, ...extra })
const own = { computer: id('2'), own: true, participant: { fingerprint: '2'.repeat(16), name: 'Jordan', vouched_by: id('1') } }
const people = [{ computer: id('1'), participant: { fingerprint: '1'.repeat(16), name: 'Mara' } }, own]
const link = (extra = {}) => ({ entry: 'e'.repeat(64), network: library, name: 'library', founder: '7'.repeat(64), agreed: true, counts: true, ...extra })
const mounted: ReturnType<typeof mount>[] = []
beforeEach(() => { localStorage.clear(); vi.useFakeTimers() })
afterEach(() => { mounted.splice(0).forEach(w => w.unmount()); vi.useRealTimers() })

type Overrides = Parameters<typeof fixtureTransport>[0]
function radio(overrides: Overrides = {}, networks: unknown[] = [network(home, 'home', 'personal'), network(studio, 'studio', 'internal'), network(makers, 'makers', 'external')], shared = false) {
  return fixtureTransport({
    network_list: { ok: true, shared, networks },
    computer_list: { ok: true, computers: [{ id: id('9'), name: 'birch', state: 'accepted' }] },
    network_participant_list: { ok: true, network_participants: people },
    network_link_list: { ok: true, network_links: [], network_link_asks: [] },
    ...overrides,
  })
}
type Fake = ReturnType<typeof radio>
async function screen(fake: Fake = radio()) {
  const w = mount(RadioScreen, { props: { words, tab: 'networks' }, global: { provide: { [radioTransport.key as symbol]: fake } } })
  mounted.push(w); await flushPromises(); return w
}
type Screen = Awaited<ReturnType<typeof screen>>
const entries = (w: Screen) => w.findAll('.network-list .list-group-item')
const entry = (w: Screen, name: string) => entries(w).find(item => item.text().includes(name))!
async function pick(w: Screen, name: string) { await entry(w, name).trigger('click'); await flushPromises() }
const card = (w: Screen, title: string) => w.findAll('.card').find(item => item.find('.card-title').exists() && item.get('.card-title').text() === title)!
const asked = (fake: Fake, op: string) => fake.calls.filter(call => call.op === op).map(call => call.request?.network)
async function tick(times = 1) { for (let i = 0; i < times; i++) { await vi.advanceTimersByTimeAsync(5000); await flushPromises() } }
const plain = (text: string) => text.replace(/\s+/g, ' ')

it('lists each network with its scope, its computers and how they connect', async () => {
  const networks = [network(home, 'home', 'personal'), network(studio, 'studio', 'internal', { work_together: true, direct_port: 7400 }), network(makers, 'makers', 'external'), network(library, 'library', 'external', { state: 'left' })]
  const w = await screen(radio({ network_link_list: request => ({ ok: true, network_links: request?.network === makers ? [link()] : request?.network === studio ? [link({ counts: false, why_not: 'no_mark' })] : [], network_link_asks: [] }) }, networks))
  expect(entries(w).map(item => plain(item.text()))).toEqual([
    'Your computers2 computers · DirectPersonal',
    'studio2 computers · Direct allowedInternalworks together',
    'makers2 computers · Relay onlyExternallinked',
    'libraryleftExternal',
  ])
  expect(entries(w)[0]!.attributes('aria-current')).toBe('true')
})

it('says what may go where', async () => {
  const text = plain(card(await screen(), 'What can go where').text())
  for (const said of ['Your own computers', 'Work and groups you trust', "Communities you don't trust with what you hold", 'Never up by itself', 'never links to an external one']) expect(text).toContain(said)
})

it('keeps the person’s computers under the personal network, with all the Computers tab did', async () => {
  const w = await screen()
  expect(card(w, 'Your computers').get('table').text()).toContain('birch')
  expect(w.findAll('button').map(b => b.text())).toEqual(expect.arrayContaining(['Add a computer', 'Trust', 'Block', 'Remove']))
  expect(w.text()).toContain('Files received')
  expect(w.text()).not.toContain('shared computer')
  await pick(w, 'studio')
  expect(w.find('table').exists()).toBe(false)
  await pick(w, 'Your computers')
  expect(w.get('table').text()).toContain('birch')
})

it('shows the person’s computers when this one is in no network', async () => {
  const w = await screen(radio({ computer_list: { ok: false, error: 'not in a fleet' } }, []))
  expect(entries(w)).toHaveLength(1)
  expect(plain(entries(w)[0]!.text())).toBe('Your computersNo personal network yet')
  expect(w.text()).toContain('This computer is in no network of yours')
  expect(w.text()).not.toContain('Linked networks')
})

it('marks this computer as shared, and a second personal network has no list here', async () => {
  const fake = radio({}, [network(home, 'home', 'personal'), network(library, 'grove', 'personal', { direct_port: 7402 })], true)
  const w = await screen(fake)
  expect(asked(fake, 'network_link_list')).toEqual([home])
  expect(w.get('tbody tr').text()).toContain('shared computer')
  expect(w.text()).toContain('never passes anything between them')
  await pick(w, 'grove')
  expect(entry(w, 'grove').text()).toContain('Direct')
  expect(w.find('table').exists()).toBe(false)
  expect(w.text()).toContain("Radio doesn't list the computers of this personal network here")
})

it('doesn’t say a shared computer is in no personal network when only a later one is left', async () => {
  const only = (scope: string) => screen(radio({ computer_list: { ok: false, error: 'not in a fleet' } }, [network(library, 'grove', scope, { direct_port: 7402 })], true))
  const w = await only('personal')
  expect(entries(w).map(item => item.get('bdi').text())).toEqual(['Your computers', 'Your computers'])
  expect(w.text()).not.toContain('No personal network yet')
  expect((await only('internal')).text()).toContain('No personal network yet')
})

it('shows one network: scope, connection, the name here, working together, links and people', async () => {
  const w = await screen()
  await pick(w, 'studio')
  const page = plain(w.get('.network-page').text())
  for (const said of ['studio', 'Internal', '2 computers', 'Your choice, on this computer only.', "through the network's relay", '“Jordan”', '2222222222222222', 'vouched for',
    'Off. It turns on only when everyone in studio turns it on.', 'None. studio can link with your personal network or another internal one']) expect(page).toContain(said)
  const rows = card(w, 'People').findAll('.list-group-item')
  expect(plain(rows[0]!.text())).toContain('“Jordan” this computer')
  expect(plain(rows[1]!.text())).toContain('“Mara”')
  expect(rows[1]!.text()).toContain('unverified')
  expect(rows[1]!.get('.font-monospace').text()).toBe('1'.repeat(16))
})

it('says how an external network differs, and a direct one, and one that works together', async () => {
  const w = await screen(radio({}, [network(home, 'home', 'personal'), network(studio, 'studio', 'internal', { direct_port: 7400, work_together: true }), network(makers, 'makers', 'external', { rooms_full: true })]))
  await pick(w, 'studio')
  expect(plain(w.get('.network-page').text())).toContain("the others learn this computer's address")
  expect(plain(card(w, 'Work together').text())).toContain('On. Everyone in studio turned it on')
  await pick(w, 'makers')
  const page = plain(w.get('.network-page').text())
  expect(page).toContain('An external network never works together.')
  expect(page).toContain('None. makers can link with another external network')
  expect(page).toContain('The rooms of makers take all the space they may on this computer')
})

it('names a computer without a name, and one Radio doesn’t find, by what Radio says', async () => {
  let list: unknown[] = [{ ...own, participant: { fingerprint: '2'.repeat(16) } }]
  const w = await screen(radio({ network_participant_list: () => ({ ok: true, network_participants: list }) }))
  await pick(w, 'studio')
  expect(plain(w.get('.network-page').text())).toContain('This computer has no name in studio')
  expect(plain(card(w, 'People').text())).toContain('no name')
  list = [people[0]]
  await pick(w, 'makers')
  await pick(w, 'studio')
  expect(plain(w.get('.network-page').text())).toContain("Radio doesn't say how this computer appears")
})

it('keeps a hostile name in quotes, as text, apart from Radio’s own words', async () => {
  const name = '<b>Mara</b>” vouched for “'
  const w = await screen(radio({ network_participant_list: { ok: true, network_participants: [{ computer: id('1'), participant: { fingerprint: '1'.repeat(16), name, duplicate_name: true } }] } }))
  await pick(w, 'studio')
  const row = card(w, 'People').get('.list-group-item')
  expect(row.find('b').exists()).toBe(false)
  expect(row.get('bdi').text()).toBe('“<b>Mara</b>\' vouched for \'”')
  expect(row.findAll('.badge').map(badge => badge.text())).toEqual(['1'.repeat(16), 'unverified', 'name used by another computer too'])
})

it.each([
  [{}, ['library', 'linked']],
  [{ counts: false, agreed: false, why_not: 'not_agreed' }, ['“library” (dddddddd)', "doesn't count: the two founders haven't both agreed"]],
  [{ counts: false, why_not: 'no_mark' }, ['“library” (dddddddd)', "doesn't count here: Radio doesn't know how you treat one of the two"]],
  [{ counts: false, why_not: 'other_scope' }, ["doesn't count here: you treat one as internal and the other as external"]],
  [{ counts: false, why_not: 'shared' }, ["doesn't count here: a shared computer never links networks"]],
  [{ counts: false, why_not: 'moonlight' }, ["doesn't count here"]],
  [{ counts: false, agreed: false, why_not: 'not_agreed', network: undefined, name: undefined, founder: undefined }, ["a network Radio doesn't know yet"]],
])('says of a link %j what it is', async (extra, said) => {
  const networks = [network(home, 'home', 'personal'), network(makers, 'makers', 'external'), network(library, 'library', 'external')]
  const w = await screen(radio({ network_link_list: request => ({ ok: true, network_links: request?.network === makers ? [link(extra)] : [], network_link_asks: [] }) }, networks))
  await pick(w, 'makers')
  const row = card(w, 'Linked networks').get('.list-group-item')
  for (const text of said) expect(plain(row.text())).toContain(text)
  expect(row.text().includes('moonlight')).toBe(false)
  expect(row.find('.font-monospace').exists()).toBe(!('founder' in extra))
  if (!('founder' in extra)) expect(row.get('.font-monospace').text()).toBe('7'.repeat(16))
})

it('never calls a link that doesn’t count by the name the person knows a network of', async () => {
  const w = await screen(radio({ network_link_list: request => ({ ok: true, network_links: request?.network === studio ? [link({ network: home, name: 'elsewhere', counts: false, why_not: 'no_mark' })] : [], network_link_asks: [] }) }))
  await pick(w, 'studio')
  const row = plain(card(w, 'Linked networks').get('.list-group-item').text())
  expect(row).toContain('“elsewhere” (aaaaaaaa)')
  expect(row).not.toContain('Your computers')
})

it('shows the personal network’s links under the person’s computers', async () => {
  const fake = radio({ network_link_list: request => ({ ok: true, network_links: request?.network === home ? [link({ network: studio, name: 'studio' })] : [], network_link_asks: [] }) })
  const w = await screen(fake)
  expect(plain(card(w, 'Linked networks').text())).toContain('studio')
  expect(entry(w, 'Your computers').text()).toContain('linked')
  // The personal network's computers go by their own names, so Radio refuses to list them as people.
  expect(asked(fake, 'network_participant_list')).not.toContain(home)
})

it.each([
  ['left', 'This computer left library, so its rooms are read only here.'],
  ['removed', 'This computer was removed from library, so its rooms are read only here.'],
  ['adrift', "This computer isn't a member of library now."],
])('says of a network that is %s only that, and asks nothing about it', async (state, said) => {
  const fake = radio({}, [network(home, 'home', 'personal'), network(library, 'library', 'internal', { state })])
  const w = await screen(fake)
  await pick(w, 'library')
  expect(plain(w.get('.network-page').text())).toContain(said)
  expect(w.text()).not.toContain('People')
  expect([...asked(fake, 'network_participant_list'), ...asked(fake, 'network_link_list')]).not.toContain(library)
})

it('shows fifty people at a time, and says when there are more than it reads', async () => {
  const many = (from: number, count: number) => Array.from({ length: count }, (_, at) => ({ computer: String(from + at).padStart(64, '0'), participant: { fingerprint: String(from + at).padStart(16, '0'), name: `n${from + at}` } }))
  let page = 0
  const fake = radio({ network_participant_list: request => { if (request?.after === undefined) page = 0; return { ok: true, network_participants: many(1000 * page++, 1000) } } }, [network(home, 'home', 'personal'), network(studio, 'studio', 'internal'), network(makers, 'makers', 'external')])
  const w = await screen(fake)
  expect(asked(fake, 'network_participant_list')).toHaveLength(20)
  expect(entry(w, 'makers').text()).toContain('more than 10,000 computers')
  await pick(w, 'makers')
  const rows = () => card(w, 'People').findAll('bdi').length
  expect(rows()).toBe(50)
  await card(w, 'People').get('button').trigger('click')
  expect(rows()).toBe(100)
  expect(card(w, 'People').text()).toContain('Radio has more here than this screen reads')
  await pick(w, 'studio')
  expect(rows()).toBe(50)
})

it('reads a network again once a minute, when it is opened, and when any network changes', async () => {
  let scope = 'external'
  const fake = radio({ network_list: () => ({ ok: true, shared: false, networks: [network(home, 'home', 'personal'), network(studio, 'studio', 'internal'), network(makers, 'makers', scope)] }) })
  const w = await screen(fake)
  const reads = () => asked(fake, 'network_participant_list').filter(at => at === studio).length
  expect(reads()).toBe(1)
  await tick(11)
  expect(reads()).toBe(1)
  await tick()
  expect(reads()).toBe(2)
  await pick(w, 'studio')
  expect(reads()).toBe(3)
  await tick()
  expect(reads()).toBe(3)
  scope = 'internal'; await tick()
  expect(reads()).toBe(4)
})

it('drops a network that is gone and shows the person’s computers again', async () => {
  let networks = [network(home, 'home', 'personal'), network(studio, 'studio', 'internal')]
  const w = await screen(radio({ network_list: () => ({ ok: true, shared: false, networks }) }))
  await pick(w, 'studio')
  networks = networks.slice(0, 1); await tick()
  expect(entries(w)).toHaveLength(1)
  expect(w.find('.network-page').exists()).toBe(false)
  expect(w.get('table').text()).toContain('birch')
})

it('says what it can’t read, and keeps the rest', async () => {
  let failing = true
  const no = { ok: false, error: 'not allowed' }
  const w = await screen(radio({
    network_participant_list: () => failing ? no : { ok: true, network_participants: people },
    network_link_list: () => failing ? no : { ok: true, network_links: [link({ counts: 'yes' })], network_link_asks: [] },
  }))
  expect(plain(entry(w, 'studio').text())).toBe('studioRelay onlyInternal')
  await pick(w, 'studio')
  expect(card(w, 'People').get('[role=alert]').text()).toContain("People can't be shown: not allowed")
  expect(card(w, 'Linked networks').get('[role=alert]').text()).toContain("Links can't be shown: not allowed")
  expect(card(w, 'Linked networks').text()).not.toContain('None.')
  expect(w.text()).not.toContain("Radio doesn't say how this computer appears")
  failing = false
  await pick(w, 'makers')
  expect(card(w, 'People').find('[role=alert]').exists()).toBe(false)
  expect(card(w, 'Linked networks').get('[role=alert]').text()).toContain('an answer this screen cannot read')
})

it.each([{ ok: false, error: 'not allowed' }, { ok: true, networks: null }])('still shows the person’s computers when the networks can’t be read: %j', async answer => {
  const w = await screen(radio({ network_list: answer }))
  expect(entries(w)).toHaveLength(1)
  expect(entries(w)[0]!.text()).toBe('Your computers')
  expect(w.get('.network-list [role=alert]').text()).toContain("Your other networks can't be shown")
  expect(w.get('table').text()).toContain('birch')
})

it('says so when Radio doesn’t run, and keeps what it showed when Radio stops later', async () => {
  const off = await screen(radio({ network_list: 'unreachable', computer_list: 'unreachable' }))
  expect(off.findAll('[role=alert]')).toHaveLength(1)
  expect(off.get('[role=alert]').text()).toContain('Your networks are saved, but none can connect until Radio starts again.')
  await off.findAll('button').find(b => b.text() === 'See the log')!.trigger('click')
  expect(off.get('.radio-view').attributes('data-tab')).toBe('status')
  let stopped = false
  const w = await screen(radio({ network_list: () => stopped ? 'unreachable' : { ok: true, networks: [network(home, 'home', 'personal'), network(studio, 'studio', 'internal')] } }))
  stopped = true; await tick()
  expect(entries(w)).toHaveLength(2)
  expect(w.get('.network-list [role=alert]').text()).toContain('Radio is not reachable')
})

it('counts the networks in the header once there is one besides the personal one', async () => {
  const detail = (w: Screen) => w.get('.card.mb-3 .text-secondary.small').text()
  expect(detail(await screen())).toBe('Version 0.0.0 · 3 networks')
  expect(detail(await screen(radio({}, [network(home, 'home', 'personal')])))).toBe('Version 0.0.0 · this computer and 1 other computer')
  expect(detail(await screen(radio({}, [network(studio, 'studio', 'internal'), network(library, 'library', 'internal', { state: 'left' })])))).toBe('Version 0.0.0 · 1 network')
})

it('follows the networks in the header while the tab is open', async () => {
  let networks = [network(home, 'home', 'personal')]
  const w = await screen(radio({ network_list: () => ({ ok: true, shared: false, networks }) }))
  networks = [...networks, network(studio, 'studio', 'internal')]; await tick()
  expect(w.get('.card.mb-3 .text-secondary.small').text()).toContain('2 networks')
})

it('reads the network the person looks at before the others', async () => {
  let name = 'studio'
  const fake = radio({ network_list: () => ({ ok: true, shared: false, networks: [network(home, 'home', 'personal'), network(studio, name, 'internal'), network(makers, 'makers', 'external')] }) })
  const w = await screen(fake)
  await pick(w, 'makers')
  const before = asked(fake, 'network_participant_list').length
  name = 'workshop'; await tick()
  expect(asked(fake, 'network_participant_list').slice(before)).toEqual([makers, studio])
})

it('forgets who was in a network and its links once this computer left it', async () => {
  let state = 'member'
  const w = await screen(radio({ network_list: () => ({ ok: true, shared: false, networks: [network(home, 'home', 'personal'), network(makers, 'makers', 'external', { state })] }),
    network_link_list: request => ({ ok: true, network_links: request?.network === makers ? [link()] : [], network_link_asks: [] }) }))
  expect(entry(w, 'makers').text()).toContain('linked')
  state = 'left'; await tick()
  expect(plain(entry(w, 'makers').text())).toBe('makersleftExternal')
})

it('keeps the people and links it has when they can’t be read again', async () => {
  let failing = false
  const answer = (good: Record<string, unknown>) => () => failing ? { ok: false, error: 'busy' } : good
  const w = await screen(radio({ network_participant_list: answer({ ok: true, network_participants: people }), network_link_list: answer({ ok: true, network_links: [link()], network_link_asks: [] }) }))
  await pick(w, 'makers')
  failing = true; await tick(12)
  expect(card(w, 'People').text()).toContain("People can't be shown: busy")
  expect(card(w, 'People').text()).toContain('“Mara”')
  expect(card(w, 'Linked networks').findAll('.list-group-item')).toHaveLength(1)
})

it('stops asking once the tab is closed', async () => {
  const fake = radio(); const w = await screen(fake)
  await w.setProps({ tab: 'status' }); await flushPromises()
  const before = asked(fake, 'network_link_list').length
  await tick(13)
  expect(asked(fake, 'network_link_list')).toHaveLength(before)
})
