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
    computer_list: { ok: true, computers: [{ id: id('9'), name: 'birch', state: 'accepted' }, { id: id('8'), name: 'elm', state: 'pending' }] },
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
  for (const said of ['Your own computers', 'Work and groups you trust', "Communities you don't trust with what you hold", 'Never up by itself', 'never links to an external one',
    // Only the app can keep these two, so the screen doesn't promise them.
    'as long as this app tells Radio where the draft came from', "can write only in that network's rooms, those it shares included"]) expect(text).toContain(said)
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
  expect(plain(entry(w, 'grove').text())).toBe('groveDirectPersonal')
  expect(w.get('.network-page .card-title').text()).toContain('grove')
  expect(w.find('table').exists()).toBe(false)
  expect(w.text()).toContain("Radio doesn't list the computers of this personal network here")
})

it('doesn’t say a shared computer is in no personal network when only a later one is left', async () => {
  const only = (scope: string) => screen(radio({ computer_list: { ok: false, error: 'not in a fleet' } }, [network(library, 'grove', scope, { direct_port: 7402 })], true))
  const w = await only('personal')
  expect(entries(w).map(item => item.get('bdi').text())).toEqual(['Your computers', 'grove'])
  expect(w.text()).not.toContain('No personal network yet')
  expect((await only('internal')).text()).toContain('No personal network yet')
})

it('says how a shared computer differs', async () => {
  const networks = [network(home, 'home', 'personal'), network(studio, 'studio', 'internal')]
  const w = await screen(radio({}, networks, true))
  expect(plain(card(w, 'Linked networks').text())).toContain('None. A shared computer never links networks.')
  await pick(w, 'studio')
  const page = plain(w.get('.network-page').text())
  expect(page).toContain('A network that a shared computer joins starts as internal, unless it was marked external there before, and only its own command line changes that.')
  expect(page).not.toContain("Radio's own alert")
  expect(page).toContain('None. A shared computer never links networks.')
})

it.each([false, true])('says nothing it can’t know of a kind of network it has never heard of, on a shared computer: %j', async shared => {
  const w = await screen(radio({}, [network(home, 'home', 'personal'), network(studio, 'studio', 'moonlit')], shared))
  expect(plain(entry(w, 'studio').text())).toBe('studio2 computersunknown network')
  await pick(w, 'studio')
  const page = plain(w.get('.network-page').text())
  expect(page).toContain("This screen doesn't know this kind of network, so it can't say how it connects or what it may link with.")
  for (const said of ['Relay only', 'relay', 'external', 'internal', 'can link with', 'Work together']) expect(page).not.toContain(said)
  expect(plain(card(w, 'Linked networks').text())).toBe(shared ? 'Linked networks None. A shared computer never links networks.' : 'Linked networks None.')
  expect(card(w, 'People').text()).toContain('“Mara”')
})

it('shows one network: scope, connection, the name here, working together, links and people', async () => {
  const w = await screen()
  await pick(w, 'studio')
  const page = plain(w.get('.network-page').text())
  for (const said of ['studio', 'Internal', '2 computers', 'Your choice, on this computer only.', "through the network's relay", "sees this computer's address", '“Jordan”', '2222222222222222', 'vouched for',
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
  expect(plain(w.get('.network-page').text())).toContain("the others learn this computer's address, and so does the network's relay")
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
  [{ counts: false, agreed: false, why_not: 'shared' }, ["doesn't count here: a shared computer never links networks"]],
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

it('never gives a link the name of a network this computer left', async () => {
  const networks = [network(home, 'home', 'personal'), network(makers, 'makers', 'external'), network(library, 'library', 'external', { state: 'left' })]
  const w = await screen(radio({ network_link_list: request => ({ ok: true, network_links: request?.network === makers ? [link({ name: 'imposter' })] : [], network_link_asks: [] }) }, networks))
  await pick(w, 'makers')
  const row = plain(card(w, 'Linked networks').get('.list-group-item').text())
  expect(row).toContain('“imposter” (dddddddd)')
  expect(row).not.toContain('library')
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
  ['left', 'This computer left \u2068library\u2069, so its rooms are read only here.'],
  ['removed', 'This computer was removed from \u2068library\u2069, so its rooms are read only here.'],
  ['adrift', "This computer isn't a member of \u2068library\u2069 now."],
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
  expect(entry(w, 'makers').text()).toContain('10,000 or more computers')
  await pick(w, 'makers')
  const rows = () => card(w, 'People').findAll('bdi').length
  expect(rows()).toBe(50)
  await card(w, 'People').get('button').trigger('click')
  expect(rows()).toBe(100)
  expect(card(w, 'People').text()).toContain('Radio may have more here than this screen reads')
  expect(plain(w.get('.network-page').text())).toContain("This computer isn't among the first 10,000, which are all this screen reads.")
  expect(w.text()).not.toContain("Radio doesn't say how this computer appears")
  await pick(w, 'studio')
  expect(rows()).toBe(50)
}, 20_000)

it('reads a network again once a minute, when it is opened, and when any network’s scope changes', async () => {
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
  const all = [network(home, 'home', 'personal'), network(studio, 'studio', 'internal')]
  let networks = all
  const w = await screen(radio({ network_list: () => ({ ok: true, shared: false, networks }) }))
  await pick(w, 'studio')
  networks = all.slice(0, 1); await tick()
  expect(entries(w)).toHaveLength(1)
  expect(w.find('.network-page').exists()).toBe(false)
  expect(w.get('table').text()).toContain('birch')
  // When it comes back, the person stays where they are.
  networks = all; await tick()
  expect(entries(w)).toHaveLength(2)
  expect(w.find('.network-page').exists()).toBe(false)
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
  stopped = false; await tick()
  expect(w.find('.network-list [role=alert]').exists()).toBe(false)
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
  let scope = 'external'
  const fake = radio({ network_list: () => ({ ok: true, shared: false, networks: [network(home, 'home', 'personal'), network(studio, 'studio', 'internal'), network(makers, 'makers', scope)] }) })
  const w = await screen(fake)
  await pick(w, 'makers')
  const before = asked(fake, 'network_participant_list').length
  scope = 'internal'; await tick()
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

it('forgets who was in a network that is gone, should it come back', async () => {
  const all = [network(home, 'home', 'personal'), network(studio, 'studio', 'internal')]
  let networks = all; let failing = false
  const w = await screen(radio({ network_list: () => ({ ok: true, shared: false, networks }), network_participant_list: () => failing ? { ok: false, error: 'busy' } : { ok: true, network_participants: people } }))
  expect(entry(w, 'studio').text()).toContain('2 computers')
  networks = all.slice(0, 1); await tick()
  networks = all; failing = true; await tick()
  expect(plain(entry(w, 'studio').text())).toBe('studioRelay onlyInternal')
})

it('asks nothing about each network while Radio is away, and shows them all again as soon as it is back', async () => {
  let away = false
  const answer = (good: Record<string, unknown>) => () => away ? 'unreachable' as const : good
  const fake = radio({ network_list: answer({ ok: true, shared: false, networks: [network(home, 'home', 'personal'), network(makers, 'makers', 'external')] }),
    network_participant_list: answer({ ok: true, network_participants: people }), network_link_list: answer({ ok: true, network_links: [link()], network_link_asks: [] }) })
  const w = await screen(fake)
  await pick(w, 'makers')
  const before = asked(fake, 'network_link_list').length
  away = true; await tick(27)
  expect(asked(fake, 'network_link_list')).toHaveLength(before)
  away = false; await tick()
  expect(w.findAll('[role=alert]')).toHaveLength(0)
  expect(entry(w, 'makers').text()).toContain('linked')
})

it('stops going through the networks when Radio goes away meanwhile and each answer takes long to fail', async () => {
  let armed = false; let away = false
  const slowly = () => new Promise<'unreachable'>(resolve => { setTimeout(() => resolve('unreachable'), 5000) })
  const answer = (good: Record<string, unknown>) => () => { if (away) return slowly(); return good }
  const people4 = answer({ ok: true, network_participants: people })
  const fake = radio({ network_list: answer({ ok: true, shared: false, networks: ['b', 'c', 'd', 'e'].map(letter => network(id(letter), `net-${letter}`, 'external')) }),
    network_participant_list: () => { away = armed; return people4() }, network_link_list: answer({ ok: true, network_links: [], network_link_asks: [] }) })
  await screen(fake)
  const asks = () => asked(fake, 'network_participant_list').length + asked(fake, 'network_link_list').length
  const before = asks()
  armed = true; await tick(42)
  expect(away).toBe(true)
  // The one under way, and at most the one after it.
  expect(asks() - before).toBeLessThanOrEqual(4)
})

it('keeps nothing of an answer from before a scope changed and changed back', async () => {
  let scope = 'external'; let asks = 0; let finish: (answer: Record<string, unknown>) => void = () => {}
  const w = await screen(radio({ network_list: () => ({ ok: true, shared: false, networks: [network(home, 'home', 'personal'), network(makers, 'makers', scope)] }),
    network_link_list: request => request?.network !== makers ? { ok: true, network_links: [], network_link_asks: [] } : asks++ ? { ok: false, error: 'busy' } : new Promise(resolve => { finish = resolve }) }))
  scope = 'internal'; await tick()
  scope = 'external'; await tick()
  finish({ ok: true, network_links: [link()], network_link_asks: [] }); await flushPromises()
  expect(asks).toBe(2)
  expect(entry(w, 'makers').text()).not.toContain('linked')
})

it('stops asking once the tab is closed', async () => {
  const fake = radio(); const w = await screen(fake)
  await w.setProps({ tab: 'status' }); await flushPromises()
  const before = asked(fake, 'network_link_list').length
  await tick(13)
  expect(asked(fake, 'network_link_list')).toHaveLength(before)
  // Nor for the links of a network whose people were on their way.
  let finish: (answer: Record<string, unknown>) => void = () => {}
  const slow = radio({ network_participant_list: () => new Promise(resolve => { finish = resolve }) }, [network(studio, 'studio', 'internal')])
  const closed = await screen(slow)
  await closed.setProps({ tab: 'status' })
  finish({ ok: true, network_participants: people }); await flushPromises()
  expect(asked(slow, 'network_participant_list')).toEqual([studio])
  expect(asked(slow, 'network_link_list')).toEqual([])
})

it('takes back an open code when the person picks a network', async () => {
  const fake = radio({ code_create: { ok: true, code: 'rj1.secret-code', code_id: 'join-id', expires_at: Date.now() / 1000 + 900 } })
  const w = await screen(fake)
  await w.findAll('button').find(b => b.text() === 'Add a computer')!.trigger('click'); await flushPromises()
  expect(w.text()).toContain('rj1.secret-code')
  await pick(w, 'studio')
  expect(fake.calls.filter(call => call.op === 'code_revoke').map(call => call.request)).toEqual([{ id: 'join-id' }])
  await pick(w, 'Your computers')
  expect(w.text()).not.toContain('rj1.secret-code')
})

it('reads the network the person picks, and the list, while another one’s answer is slow', async () => {
  let networks = [network(home, 'home', 'personal'), network(studio, 'studio', 'internal'), network(makers, 'makers', 'external')]
  const fake = radio({ network_list: () => ({ ok: true, shared: false, networks }),
    network_participant_list: request => request?.network === studio ? new Promise(() => {}) : { ok: true, network_participants: people } })
  const w = await screen(fake)
  expect(plain(entry(w, 'makers').text())).toBe('makersRelay onlyExternal')
  await tick()
  expect(plain(entry(w, 'makers').text())).toBe('makers2 computers · Relay onlyExternal')
  await pick(w, 'makers')
  expect(card(w, 'People').text()).toContain('“Mara”')
  networks = networks.slice(0, 2); await tick()
  expect(entries(w)).toHaveLength(2)
  // The slow one is asked once, however often the person opens it.
  await pick(w, 'studio')
  expect(asked(fake, 'network_participant_list').filter(at => at === studio)).toHaveLength(1)
})

it('reads no network again when only whether it works together changes', async () => {
  let on = false
  const fake = radio({ network_list: () => ({ ok: true, shared: false, networks: [network(home, 'home', 'personal'), network(studio, 'studio', 'internal', { work_together: on = !on })] }) })
  const w = await screen(fake)
  // The header reads the list too, once and then only when the tab says something changed.
  expect(asked(fake, 'network_list')).toHaveLength(2)
  await tick(5)
  expect(entry(w, 'studio').text()).toMatch(/Internal(works together)?$/)
  expect(asked(fake, 'network_participant_list')).toEqual([studio])
  expect(asked(fake, 'network_link_list')).toEqual([home, studio])
  expect(asked(fake, 'network_list')).toHaveLength(7)
})

it('drops “linked” at once when a scope changes, and when the links can’t be read', async () => {
  let scope = 'external'; let failing = false
  const w = await screen(radio({ network_list: () => ({ ok: true, shared: false, networks: [network(home, 'home', 'personal'), network(makers, 'makers', scope)] }),
    network_link_list: request => failing ? { ok: false, error: 'busy' } : { ok: true, network_links: request?.network === makers ? [link()] : [], network_link_asks: [] } }))
  expect(entry(w, 'makers').text()).toContain('linked')
  scope = 'internal'; await tick()
  expect(entry(w, 'makers').text()).toContain('linked')
  failing = true; scope = 'external'; await tick()
  expect(entry(w, 'makers').text()).not.toContain('linked')
  await pick(w, 'makers')
  expect(card(w, 'Linked networks').findAll('.list-group-item')).toHaveLength(0)
  failing = false; await pick(w, 'Your computers'); await pick(w, 'makers')
  expect(entry(w, 'makers').text()).toContain('linked')
  failing = true; await tick(12)
  expect(card(w, 'Linked networks').findAll('.list-group-item')).toHaveLength(1)
  expect(entry(w, 'makers').text()).not.toContain('linked')
})

it('keeps nothing of an answer from before a scope changed', async () => {
  let scope = 'external'; let asks = 0; let finish: (answer: Record<string, unknown>) => void = () => {}
  const w = await screen(radio({ network_list: () => ({ ok: true, shared: false, networks: [network(home, 'home', 'personal'), network(makers, 'makers', scope)] }),
    network_link_list: request => request?.network !== makers ? { ok: true, network_links: [], network_link_asks: [] } : asks++ ? { ok: false, error: 'busy' } : new Promise(resolve => { finish = resolve }) }))
  scope = 'internal'; await tick()
  finish({ ok: true, network_links: [link()], network_link_asks: [] }); await flushPromises()
  expect(asks).toBe(2)
  expect(entry(w, 'makers').text()).not.toContain('linked')
})

it('asks again soon for what it couldn’t read, then less and less often', async () => {
  let failing = true
  const fake = radio({ network_participant_list: request => failing && request?.network === studio ? { ok: false, error: 'busy' } : { ok: true, network_participants: people } })
  const w = await screen(fake)
  const reads = (op: string) => asked(fake, op).filter(at => at === studio).length
  const seen: number[] = []
  for (let at = 0; at < 40; at++) { const before = reads('network_participant_list'); await tick(); if (reads('network_participant_list') > before) seen.push(at + 1) }
  expect(seen).toEqual([1, 3, 7, 15, 27, 39])
  // The half that answers keeps its own pace.
  expect(reads('network_link_list')).toBe(4)
  failing = false; await tick(12)
  expect(entry(w, 'studio').text()).toContain('2 computers')
  const after = reads('network_participant_list'); failing = true; await tick(13)
  expect(reads('network_participant_list')).toBe(after + 2)
})

it('shows no people when one of them can’t be read', async () => {
  const w = await screen(radio({ network_participant_list: { ok: true, network_participants: [...people, { computer: id('3'), participant: {} }] } }))
  await pick(w, 'studio')
  expect(card(w, 'People').get('[role=alert]').text()).toContain('an answer this screen cannot read')
  expect(card(w, 'People').text()).not.toContain('Mara')
})
