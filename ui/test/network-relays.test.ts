import { flushPromises, mount } from '@vue/test-utils'
import { afterEach, beforeEach, expect, it, vi } from 'vitest'
import RadioScreen from '../src/RadioScreen.vue'
import { radioTransport } from '../src/transport'
import { fixtureTransport } from './fake-transport'

const words = { deliberations: 'Panels', deliberation: 'Panel', thisComputer: 'this computer', person: 'sam' }
const id = (letter: string) => letter.repeat(64)
const [home, studio, makers] = ['a', 'b', 'c'].map(id) as [string, string, string]
const network = (at: string, name: string, scope: string, extra = {}) => ({ id: at, name, scope, state: 'member', work_together: false, ...extra })
const all = [network(home, 'home', 'personal'), network(studio, 'studio', 'internal'), network(makers, 'makers', 'external')]
const [birch, elm] = ['https://birch.example', 'https://elm.example:8443/radio'] as [string, string]
const mounted: ReturnType<typeof mount>[] = []
beforeEach(() => { localStorage.clear(); vi.useFakeTimers() })
afterEach(() => { mounted.splice(0).forEach(w => w.unmount()); vi.useRealTimers() })

type Overrides = NonNullable<Parameters<typeof fixtureTransport>[0]>
interface Setup { relays?: string[] | Record<string, string[]>; marks?: string[]; overrides?: Overrides; networks?: unknown[]; shared?: boolean }
/** A Radio that keeps marks as the daemon does: asked, it only says that it asks, and `say` is the person's yes. */
function radio({ relays = [birch, elm], marks = [], overrides = {}, networks = all, shared = false }: Setup = {}) {
  const marked = new Set(marks)
  const asked: { url: string; known: boolean }[] = []
  const fake = fixtureTransport({
    network_list: { ok: true, shared, networks },
    computer_list: { ok: true, computers: [] },
    network_participant_list: { ok: true, network_participants: [] },
    network_link_list: { ok: true, network_links: [], network_link_asks: [] },
    network_relay_list: request => ({ ok: true, network: { id: request!.network, relays: Array.isArray(relays) ? relays : relays[request!.network as string] ?? [], relay_weights: [] } }),
    network_relay_known: request => {
      if (request?.url === undefined) return { ok: true, known_relays: [...marked].sort() }
      asked.push(request as { url: string; known: boolean })
      return { ok: true, confirming: true }
    },
    ...overrides,
  })
  function say(): void {
    const { url, known } = asked.at(-1)!
    const mark = /^https:\/\/[^/]+$/.test(url) ? `${url}/` : url
    if (known) marked.add(mark); else marked.delete(mark)
  }
  return { ...fake, asked, say }
}
type Fake = ReturnType<typeof radio>
async function screen(fake: Fake) {
  const w = mount(RadioScreen, { props: { words, tab: 'networks' }, global: { provide: { [radioTransport.key as symbol]: fake } } })
  mounted.push(w); await flushPromises(); return w
}
type Screen = Awaited<ReturnType<typeof screen>>
async function pick(w: Screen, name: string) { await w.findAll('.network-list .list-group-item').find(item => item.text().includes(name))!.trigger('click'); await flushPromises() }
async function open(fake: Fake, name = 'studio') { const w = await screen(fake); await pick(w, name); return w }
const find = (w: Screen) => w.findAll('.card').find(item => item.find('.card-title').exists() && item.get('.card-title').text() === 'Relays')
const card = (w: Screen) => find(w)!
const row = (w: Screen, relay: string) => card(w).findAll('.list-group-item').find(item => item.get('bdi').text() === relay)!
const rows = (w: Screen) => card(w).findAll('.list-group-item').map(item => plain(item.text()))
const plain = (text: string) => text.replace(/\s+/g, ' ').trim()
async function tick(times = 1) { for (let i = 0; i < times; i++) { await vi.advanceTimersByTimeAsync(5000); await flushPromises() } }
async function press(w: Screen, relay: string) { await row(w, relay).get('button.btn-sm').trigger('click'); await flushPromises() }
const sent = (fake: Fake, op: string) => fake.calls.filter(call => call.op === op)
const refuse = (error: string): Overrides => ({ network_relay_known: request => request?.url === undefined ? { ok: true, known_relays: [] } : { ok: false, error } })
const marked = (relay: string) => `${relay}yours or your household'sTake the mark off`
const unmarked = (relay: string) => `${relay}not marked as yoursMark as yours`

it('lists a network’s relays, and which of them the person marked', async () => {
  // Radio keeps the mark of an address without a path with a slash after it.
  const fake = radio({ marks: [`${birch}/`] })
  const w = await open(fake)
  expect(rows(w)).toEqual([marked(birch), unmarked(elm)])
  expect(row(w, elm).get('bdi').classes()).toContain('text-break')
  expect(row(w, elm).get('button').attributes('aria-label')).toBe(`Mark as yours: ${elm}`)
  expect(sent(fake, 'network_relay_list')[0]!.request).toEqual({ network: studio })
  expect(sent(fake, 'network_relay_known')[0]!.request).toBeUndefined()
})

it('says what a mark does, and that a relay is added in a terminal', async () => {
  const said = plain(card(await open(radio())).text())
  for (const words of ['on this computer only', 'you or your household run', 'an outside security review', 'joins a network only once each relay it uses is marked',
    'In a network, this computer uses the relays listed here, marked or not', "Taking a mark off doesn't change that",
    "Only the network's founder adds or removes a relay", 'secret token', 'radio network relay add <network> <address>', 'waits for the token: paste it, press Return, then Control-D. Never put the token in the command itself']) expect(said).toContain(words)
  expect(said).not.toContain('shared computer')
})

it('says what it means that a network has none', async () => {
  const w = await open(radio({ relays: [] }))
  expect(plain(card(w).text())).toContain("None. Until studio has one, its computers can't reach each other.")
  expect(card(w).find('button').exists()).toBe(false)
  expect(card(w).text()).not.toContain('Loading')
  expect(card(w).text()).toContain('radio network relay add')
})

it('asks Radio to mark one, and shows it as marked only once Radio says so', async () => {
  const fake = radio()
  const w = await open(fake)
  await press(w, birch)
  expect(fake.asked).toEqual([{ url: birch, known: true }])
  expect(plain(row(w, birch).get('[role=status]').text())).toBe('Radio asks you about this in its own alert, for two minutes once it shows. The alert calls it a relay you trust. It stays unmarked until you choose Change there.')
  expect(row(w, birch).text()).toContain('not marked as yours')
  expect(row(w, elm).find('[role=status]').exists()).toBe(false)
  await tick(3)
  expect(row(w, birch).find('[role=status]').exists()).toBe(true)
  fake.say(); await tick()
  expect(rows(w)).toEqual([marked(birch), unmarked(elm)])
})

it('asks Radio to take a mark off', async () => {
  const fake = radio({ marks: [elm] })
  const w = await open(fake)
  await press(w, elm)
  expect(fake.asked).toEqual([{ url: elm, known: false }])
  expect(plain(row(w, elm).get('[role=status]').text())).toContain('It stays marked until you choose Change there.')
  await tick()
  expect(row(w, elm).find('[role=status]').exists()).toBe(true)
  fake.say(); await tick()
  expect(rows(w)).toEqual([unmarked(birch), unmarked(elm)])
})

it('lets the person put the note away after a Cancel, and ask again', async () => {
  const fake = radio()
  const w = await open(fake)
  await press(w, birch)
  await row(w, birch).get('.btn-close').trigger('click')
  expect(row(w, birch).find('[role=status]').exists()).toBe(false)
  await press(w, birch)
  expect(fake.asked).toHaveLength(2)
  expect(row(w, birch).find('[role=status]').exists()).toBe(true)
})

it('keeps the note while the person looks elsewhere, and shows it in each network with that relay', async () => {
  const fake = radio({ relays: { [studio]: [birch], [makers]: [birch, elm] } })
  const w = await open(fake)
  await press(w, birch)
  await pick(w, 'makers')
  expect(card(w).findAll('.list-group-item')).toHaveLength(2)
  expect(row(w, birch).find('[role=status]').exists()).toBe(true)
  expect(row(w, elm).find('[role=status]').exists()).toBe(false)
  await pick(w, 'Your computers')
  fake.say()
  await pick(w, 'studio')
  expect(rows(w)).toEqual([marked(birch)])
})

it('takes one press at a time for a relay', async () => {
  let answer!: (value: Record<string, unknown>) => void
  const fake = radio({ overrides: { network_relay_known: request => request?.url === undefined ? { ok: true, known_relays: [] } : new Promise(resolve => { answer = resolve }) } })
  const w = await open(fake)
  await press(w, birch)
  expect(row(w, birch).get('button').attributes('disabled')).toBeDefined()
  expect(row(w, elm).get('button').attributes('disabled')).toBeUndefined()
  await tick()
  expect(row(w, birch).get('button').attributes('disabled')).toBeDefined()
  answer({ ok: true, confirming: true }); await flushPromises()
  expect(row(w, birch).get('button').attributes('disabled')).toBeUndefined()
  expect(row(w, birch).find('[role=status]').exists()).toBe(true)
})

it('asks once when a relay is pressed twice at once', async () => {
  const fake = radio()
  const w = await open(fake)
  const button = row(w, birch).get('button').element as HTMLButtonElement
  button.click(); button.click(); await flushPromises()
  expect(fake.asked).toHaveLength(1)
})

it('waits for Radio’s answer though the mark changed already, and then drops the note', async () => {
  let answer!: () => void
  const fake = radio()
  const call = fake.call
  fake.call = async (op, request) => { const said = await call(op, request); if (request?.url) await new Promise<void>(resolve => { answer = resolve }); return said }
  const w = await open(fake)
  await press(w, birch)
  fake.say(); await tick()
  expect(row(w, birch).get('button').attributes('disabled')).toBeDefined()
  answer(); await flushPromises(); await tick()
  expect(rows(w)).toEqual([marked(birch), unmarked(elm)])
})

it.each([
  ['that change already waits for confirmation', 'Radio is asking you about this relay already. Answer its own alert first.'],
  ["this computer cannot show Radio's confirmation", "Radio can't ask you on this computer, so this changes only with the radio command, while Radio is stopped."],
  ["a shared computer's marks change only at its own command line", 'This is a shared computer, so this changes only at its own command line.'],
  ['at most 64 relays are marked', 'You have marked 64 relays, the most Radio keeps. Take the mark off another one first.'],
  ['too many steps wait for confirmation', 'Radio has several questions waiting for you already. Answer those first.'],
  ['the lantern is out', 'Radio refused it: the lantern is out'],
])('says what a refusal means: %s', async (error, said) => {
  const w = await open(radio({ overrides: refuse(error) }))
  await press(w, birch)
  expect(plain(row(w, birch).get('[role=alert]').text())).toBe(said)
  expect(row(w, birch).find('[role=status]').exists()).toBe(false)
  expect(row(w, birch).get('button').attributes('disabled')).toBeUndefined()
})

it('keeps the note when a second press finds that Radio asks already', async () => {
  const answers = [{ ok: true, confirming: true }, { ok: false, error: 'that change already waits for confirmation' }]
  const w = await open(radio({ overrides: { network_relay_known: request => request?.url === undefined ? { ok: true, known_relays: [] } : answers.shift()! } }))
  await press(w, birch); await press(w, birch)
  expect(row(w, birch).find('[role=status]').exists()).toBe(true)
  expect(row(w, birch).get('[role=alert]').text()).toContain('already')
  await row(w, birch).get('.btn-close').trigger('click')
  expect(rows(w)).toEqual([unmarked(birch), unmarked(elm)])
})

it('drops an old refusal at the next press, and when the person opens another network', async () => {
  let answer: Record<string, unknown> | Promise<never> = { ok: false, error: 'the lantern is out' }
  const w = await open(radio({ overrides: { network_relay_known: request => request?.url === undefined ? { ok: true, known_relays: [] } : answer } }))
  await press(w, birch)
  expect(row(w, birch).find('[role=alert]').exists()).toBe(true)
  await pick(w, 'makers')
  expect(rows(w)).toEqual([unmarked(birch), unmarked(elm)])
  await press(w, birch)
  answer = new Promise<never>(() => {})
  await press(w, birch)
  expect(row(w, birch).find('[role=alert]').exists()).toBe(false)
})

it('doesn’t say a mark changed when Radio didn’t say that it asks, or didn’t answer', async () => {
  let answer: Record<string, unknown> | 'unreachable' = { ok: true, known_relays: [`${birch}/`] }
  const w = await open(radio({ overrides: { network_relay_known: request => request?.url === undefined ? { ok: true, known_relays: [] } : answer } }))
  await press(w, birch)
  expect(row(w, birch).get('[role=alert]').text()).toBe("Radio's answer couldn't be read. See whether the mark changed before you try again.")
  expect(row(w, birch).text()).toContain('not marked as yours')
  answer = 'unreachable'
  await press(w, birch)
  expect(row(w, birch).get('[role=alert]').text()).toBe("Radio didn't answer. It may still ask you in its own alert. See whether the mark changed before you try again.")
})

it('drops what it said of a relay once its mark changed, however that came', async () => {
  const fake = radio()
  const call = fake.call
  // Radio took the request, but its answer was lost.
  fake.call = async (op, request) => { const answer = await call(op, request); if (request?.url) throw new Error('no answer'); return answer }
  const w = await open(fake)
  await press(w, birch)
  await tick()
  expect(row(w, birch).find('[role=alert]').exists()).toBe(true)
  fake.say(); await tick()
  expect(rows(w)).toEqual([marked(birch), unmarked(elm)])
})

it('changes no mark of a shared computer’s', async () => {
  const w = await open(radio({ marks: [`${birch}/`], shared: true }))
  expect(rows(w)).toEqual([`${birch}yours or your household's`, `${elm}not marked as yours`])
  expect(plain(card(w).text())).toContain('This is a shared computer, so a mark changes only at its own command line, while Radio is stopped: radio network relay known <address>, with --unmark after it to take one off.')
})

it('keeps what it knew when Radio can’t say it again, and says so', async () => {
  let up = true
  const fake = radio({ marks: [`${birch}/`] })
  const call = fake.call
  fake.call = async (op, request) => !up && op.startsWith('network_relay_') ? { ok: false, error: 'the network store is busy' } : call(op, request)
  const w = await open(fake)
  up = false; await tick()
  expect(card(w).findAll('[role=alert]').map(item => plain(item.text()))).toEqual(["Relays can't be read again, so this list may be old: the network store is busy", "Your marks can't be read again, so what you see here may be old: the network store is busy"])
  expect(rows(w)).toEqual([marked(birch), unmarked(elm)])
  // The next network starts without what was said under this one.
  await pick(w, 'Your computers')
  fake.call = async (op, request) => op.startsWith('network_relay_') ? new Promise<never>(() => {}) : call(op, request)
  await pick(w, 'makers')
  expect(card(w).find('[role=alert]').exists()).toBe(false)
  expect(card(w).text()).toContain('Loading relays…')
})

it('says so once Radio can say it again', async () => {
  let up = true
  const fake = radio()
  const call = fake.call
  fake.call = async (op, request) => !up && op.startsWith('network_relay_') ? { ok: false, error: 'the network store is busy' } : call(op, request)
  const w = await open(fake)
  up = false; await tick()
  expect(card(w).findAll('[role=alert]')).toHaveLength(2)
  up = true; await tick()
  expect(card(w).find('[role=alert]').exists()).toBe(false)
})

it('offers no mark while it can’t say which relays have one', async () => {
  const w = await open(radio({ overrides: { network_relay_known: { ok: false, error: 'the link folder is not usable' } } }))
  expect(rows(w)).toEqual([birch, elm])
  expect(card(w).get('[role=alert]').text()).toBe("Your marks can't be shown: the link folder is not usable")
})

it.each([
  [{ network_relay_list: { ok: true, network: { id: studio, relays: [7] } } }, "Relays can't be shown: Radio sent an answer this screen cannot read"],
  [{ network_relay_list: { ok: true, network: null } }, "Relays can't be shown: Radio sent an answer this screen cannot read"],
  [{ network_relay_known: { ok: true, known_relays: 'all' } }, "Your marks can't be shown: Radio sent an answer this screen cannot read"],
] as [Overrides, string][])('says so when it can’t read an answer: %j', async (overrides, said) => {
  const w = await open(radio({ overrides }))
  expect(card(w).get('[role=alert]').text()).toBe(said)
  expect(card(w).text()).not.toContain('Loading')
})

it('shows an address as text', async () => {
  const odd = 'https://relay.example/<b>yours</b>'
  const w = await open(radio({ relays: [odd] }))
  expect(row(w, odd).find('b').exists()).toBe(false)
  expect(rows(w)).toEqual([unmarked(odd)])
})

it('never shows one network’s relays under another', async () => {
  let answer!: () => void
  const fake = radio({ overrides: { network_relay_list: request => request!.network === studio
    ? new Promise(resolve => { answer = () => resolve({ ok: true, network: { id: studio, relays: [birch] } }) }) : { ok: true, network: { id: makers, relays: [elm] } } } })
  const w = await open(fake)
  expect(card(w).text()).toContain('Loading relays…')
  await pick(w, 'makers')
  answer(); await flushPromises()
  expect(rows(w)).toEqual([unmarked(elm)])
  await pick(w, 'studio')
  expect(card(w).text()).toContain('Loading relays…')
  expect(card(w).find('.list-group-item').exists()).toBe(false)
})

it('goes on asking about the network that is open now, never the one before', async () => {
  const fake = radio({ relays: { [studio]: [birch], [makers]: [elm] } })
  const w = await open(fake)
  await pick(w, 'makers'); await tick(2)
  expect(sent(fake, 'network_relay_list').map(call => call.request?.network)).toEqual([studio, makers, makers, makers])
  expect(rows(w)).toEqual([unmarked(elm)])
})

it('asks no more when it goes away while Radio still answers', async () => {
  let answer!: () => void
  const fake = radio({ overrides: { network_relay_list: () => new Promise(resolve => { answer = () => resolve({ ok: true, network: { id: studio, relays: [birch] } }) }) } })
  const w = await open(fake)
  w.unmount(); mounted.pop()
  answer(); await flushPromises(); await tick(3)
  expect(sent(fake, 'network_relay_list')).toHaveLength(1)
})

it('asks about the relays of the open network only, and of no other kind', async () => {
  const fake = radio({ networks: [...all, network(id('d'), 'orchard', 'internal', { state: 'left' }), network(id('e'), 'grove', 'moonlit')] })
  const w = await screen(fake)
  await tick(2)
  for (const name of ['orchard', 'grove', 'Your computers']) { await pick(w, name); await tick(); expect(find(w)).toBeUndefined() }
  expect(sent(fake, 'network_relay_list')).toEqual([])
  expect(sent(fake, 'network_relay_known')).toEqual([])
  await pick(w, 'makers'); await tick(2)
  expect(sent(fake, 'network_relay_list').map(call => call.request?.network)).toEqual([makers, makers, makers])
  w.unmount(); mounted.pop(); await tick(3)
  expect(sent(fake, 'network_relay_list')).toHaveLength(3)
})
