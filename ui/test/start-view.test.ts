import { flushPromises, mount } from '@vue/test-utils'
import { afterEach, beforeEach, expect, it, vi } from 'vitest'
import RadioScreen from '../src/RadioScreen.vue'
import { radioTransport } from '../src/transport'
import { fixture, fixtureTransport } from './fake-transport'

const words = { deliberations: 'Panels', deliberation: 'Panel', thisComputer: 'this computer', person: 'sam' }
const id = (letter: string) => letter.repeat(64)
const [home, club] = ['a', 'b'].map(id) as [string, string]
const network = (at: string, name: string, scope: string, extra = {}) => ({ id: at, name, scope, state: 'member', work_together: false, ...extra })
const personalFile = '/Users/jordan/.config/radio/recovery.key'
const clubFile = `/Users/jordan/.config/radio/networks/${club}.recovery.key`
const refusal = (error: string) => ({ ok: false, error })
const mounted: ReturnType<typeof mount>[] = []
beforeEach(() => { localStorage.clear(); vi.useFakeTimers() })
afterEach(() => { mounted.splice(0).forEach(w => w.unmount()); vi.useRealTimers(); vi.unstubAllGlobals() })

type Row = ReturnType<typeof network>
type Overrides = NonNullable<Parameters<typeof fixtureTransport>[0]>
/** A Radio that holds these networks, and starts one more when asked. */
function radio(rows: Row[] = [], overrides: Overrides = {}, shared = false) {
  const lists = { rows }
  const fake = fixtureTransport({
    network_list: () => ({ ok: true, shared, networks: lists.rows }),
    computer_list: () => lists.rows.some(row => row.scope === 'personal') ? { ok: true, computers: [] } : refusal('not in a fleet'),
    network_participant_list: { ok: true, network_participants: [] }, network_link_list: { ok: true, network_links: [], network_link_asks: [] },
    network_init: request => {
      const { name, scope } = request as { name: string; scope: string }
      const row = network(scope === 'personal' ? home : club, name, scope)
      lists.rows = [...lists.rows, row]
      return { ok: true, network: { ...row, version: 1, founder: id('7') }, recovery_file: scope === 'personal' ? personalFile : clubFile }
    },
    ...overrides,
  })
  return Object.assign(fake, { lists })
}
type Fake = ReturnType<typeof radio>
async function screen(fake: Fake) {
  const w = mount(RadioScreen, { props: { words, tab: 'networks' }, global: { provide: { [radioTransport.key as symbol]: fake } } })
  mounted.push(w); await flushPromises(); return w
}
type Screen = Awaited<ReturnType<typeof screen>>
const plain = (text: string) => text.replace(/\s+/g, ' ').trim()
const button = (w: Screen, text: string) => w.findAll('button').find(item => item.text() === text)
async function press(w: Screen, text: string) { expect(button(w, text), text).toBeDefined(); await button(w, text)!.trigger('click'); await flushPromises() }
const starts = (fake: Fake) => fake.calls.filter(call => call.op === 'network_init').map(call => call.request)
const kind = (w: Screen, value: string) => w.get<HTMLInputElement>(`form input[type=radio][value=${value}]`)
const nameBox = (w: Screen) => w.get<HTMLInputElement>('form input[type=text]')
const entries = (w: Screen) => w.findAll('.network-list .list-group-item')
const keyCard = (w: Screen) => w.find('[data-recovery-key]')
async function start(w: Screen, name: string, scope?: string) {
  await press(w, 'Start')
  if (scope) await kind(w, scope).setValue(true)
  await nameBox(w).setValue(name)
  await w.get('form').trigger('submit'); await flushPromises()
}
const mine = () => network(home, 'home', 'personal')

it('offers to start or join a network on the empty page of a computer in none', async () => {
  const w = await screen(radio())
  expect(plain(entries(w)[0]!.text())).toBe('Your computersNo personal network yet')
  const empty = plain(w.get('.empty').text())
  expect(empty).toContain('This computer is in no network yet')
  expect(empty).toContain('Start one here, or join one with a code from somebody who is in it.')
  expect(w.find('table').exists()).toBe(false)
  expect(w.text()).not.toContain('Files received')
  await w.findAll('.empty button').find(item => item.text() === 'Join a network')!.trigger('click')
  expect(w.text()).toContain('Invite code')
  await press(w, 'Cancel')
  await press(w, 'Start a network')
  expect(w.get('form .card-title').text()).toBe('Start a network')
})

it('says on the empty page when Radio stopped answering', async () => {
  let gone = false
  const fake = radio([], { computer_list: () => gone ? 'unreachable' : refusal('not in a fleet') })
  const w = await screen(fake)
  expect(w.find('.empty').exists()).toBe(true)
  expect(w.find('[role=alert]').exists()).toBe(false)
  gone = true
  await vi.advanceTimersByTimeAsync(10_000); await flushPromises()
  expect(w.find('.empty').exists()).toBe(true)
  expect(w.get('.empty').element.closest('.card')!.querySelector('[role=alert]')).not.toBeNull()
})

it('waits for Radio to say what the person has before it offers a kind', async () => {
  // The header asks too.
  const answers: ((value: Record<string, unknown>) => void)[] = []
  const w = await screen(radio([], { network_list: () => new Promise(resolve => { answers.push(resolve) }) }))
  await press(w, 'Start')
  expect(w.text()).toContain('Loading networks…')
  expect(w.find('form').exists()).toBe(false)
  for (const answer of answers) answer({ ok: true, networks: [mine()] })
  await flushPromises()
  expect(kind(w, 'internal').element.checked).toBe(true)
})

it('keeps the person’s computers while only the list of networks is behind', async () => {
  const w = await screen(radio([], { computer_list: { ok: true, computers: [] } }))
  expect(w.find('.empty').exists()).toBe(false)
  expect(button(w, 'Add a computer')).toBeDefined()
})

it('still shows the files that came while this computer was in a network', async () => {
  const w = await screen(radio([], { deliveries: fixture('90-deliveries'), about: { ok: true, about: { ...fixture('100-about').about, apps: [{ app: 'lantern' }] } } }))
  expect(w.find('.empty').exists()).toBe(true)
  expect(w.text()).toContain('Files received')
})

it('keeps the list of the person’s computers where this one is only in other people’s networks', async () => {
  const w = await screen(radio([network(club, 'book-club', 'internal')]))
  expect(w.find('.empty').exists()).toBe(false)
  expect(w.get('table').text()).toContain('To start one for your own computers, choose Start above the list of networks.')
})

it('starts the person’s own network first, and says where its recovery key is until they say it is safe', async () => {
  const fake = radio()
  const w = await screen(fake)
  await press(w, 'Start a network')
  expect(kind(w, 'personal').element.checked).toBe(true)
  expect(w.get('form').text()).not.toContain('Nobody can join until')
  await nameBox(w).setValue(' home ')
  const before = fake.calls.filter(call => call.op === 'about').length
  await w.get('form').trigger('submit'); await flushPromises()
  expect(starts(fake)).toEqual([{ name: 'home', scope: 'personal' }])
  // Its page, straight after.
  expect(w.find('form').exists()).toBe(false)
  expect(entries(w)[0]!.attributes('aria-current')).toBe('true')
  expect(plain(entries(w)[0]!.text())).toContain('key to save')
  expect(w.get('table').text()).toContain('No other computers yet')
  const card = keyCard(w)
  expect(card.get('.card-title').text()).toBe('home is started')
  expect(card.get<HTMLInputElement>('input[readonly]').element.value).toBe(personalFile)
  for (const said of ['Radio wrote the network\'s recovery key to a file, once', 'Save the key in your password manager', 'Delete the file, and empty the Trash', "Radio can't check this", "Radio can't do that yet"]) expect(plain(card.text())).toContain(said)
  // The header counts the computers.
  expect(fake.calls.filter(call => call.op === 'about').length).toBeGreaterThan(before)
  const done = card.findAll('button').find(item => item.text() === 'Done')!
  expect(done.attributes('disabled')).toBeDefined()
  await card.get('input[type=checkbox]').setValue(true)
  await done.trigger('click'); await flushPromises()
  expect(keyCard(w).exists()).toBe(false)
  expect(w.text()).not.toContain('key to save')
  mounted.splice(0).forEach(item => item.unmount())
  expect(keyCard(await screen(fake)).exists()).toBe(false)
})

it.each([['internal', 'A group you trust'], ['external', 'A community']])('starts an %s network, on its own page', async scope => {
  const fake = radio([mine()])
  const w = await screen(fake)
  await start(w, 'book-club', scope)
  expect(starts(fake)).toEqual([{ name: 'book-club', scope }])
  expect(w.get('.network-page').text()).toContain('book-club')
  expect(keyCard(w).get<HTMLInputElement>('input[readonly]').element.value).toBe(clubFile)
  expect(entries(w).map(item => item.text().includes('key to save'))).toEqual([false, true])
  // Only on that network's page.
  await entries(w)[0]!.trigger('click'); await flushPromises()
  expect(keyCard(w).exists()).toBe(false)
})

it('offers no second network of the person’s own, and says a group’s needs a relay', async () => {
  const w = await screen(radio([mine()]))
  await press(w, 'Start')
  expect(kind(w, 'personal').element.disabled).toBe(true)
  expect(w.get('form').text()).toContain('You have this one already: home.')
  expect(kind(w, 'internal').element.checked).toBe(true)
  expect(plain(w.get('form').text())).toContain('Nobody can join until the network has a relay, the server its computers meet through. You add it in a terminal, with radio network relay add.')
})

it('remembers the key after the app was closed, on each network’s page', async () => {
  const fake = radio()
  await start(await screen(fake), 'home')
  mounted.splice(0).forEach(item => item.unmount())
  const w = await screen(fake)
  expect(keyCard(w).get('.card-title').text()).toBe('home is started')
  await start(w, 'book-club')
  mounted.splice(0).forEach(item => item.unmount())
  const again = await screen(fake)
  expect(entries(again).map(item => item.text().includes('key to save'))).toEqual([true, true])
  await entries(again)[1]!.trigger('click'); await flushPromises()
  expect(keyCard(again).get('.card-title').text()).toBe('book-club is started')
})

it('keeps the key’s place while the app stores nothing', async () => {
  vi.stubGlobal('localStorage', { getItem: () => { throw new Error('no storage') }, setItem: () => { throw new Error('no storage') } })
  const w = await screen(radio())
  await start(w, 'home')
  expect(keyCard(w).exists()).toBe(true)
  await press(w, 'Rooms'); await press(w, 'Networks')
  expect(keyCard(w).exists()).toBe(true)
})

it('keeps what another window of the app remembered', async () => {
  const fake = radio([mine()])
  const w = await screen(fake)
  localStorage.setItem('radio-ui.recovery-keys.v1', JSON.stringify([{ id: home, name: 'home', path: personalFile }]))
  await start(w, 'book-club')
  mounted.splice(0).forEach(item => item.unmount())
  expect(entries(await screen(fake)).map(item => item.text().includes('key to save'))).toEqual([true, true])
})

it('passes over a stored entry that is no key file of a network, and keeps the others', async () => {
  const good = { id: home, name: 'home', path: personalFile }
  const bad = [null, { id: 1 }, { ...good, id: club, path: '/Users/jordan/Documents/taxes.pdf' }, { ...good, id: club, path: clubFile, name: 'Open this' }, { ...good, id: club, path: `/tmp/networks/${home}.recovery.key` }]
  localStorage.setItem('radio-ui.recovery-keys.v1', JSON.stringify([...bad, good]))
  const w = await screen(radio([mine(), network(club, 'book-club', 'internal')]))
  expect(entries(w).map(item => item.text().includes('key to save'))).toEqual([true, false])
  expect(keyCard(w).get('.card-title').text()).toBe('home is started')
  mounted.splice(0).forEach(item => item.unmount())
  localStorage.setItem('radio-ui.recovery-keys.v1', '{')
  expect(keyCard(await screen(radio([mine()]))).exists()).toBe(false)
})

it('follows what another window of the app starts, and what is said to be safe there', async () => {
  const w = await screen(radio([mine()]))
  const other = (files: unknown[] | null, key: string | null = 'radio-ui.recovery-keys.v1') => {
    if (files) localStorage.setItem('radio-ui.recovery-keys.v1', JSON.stringify(files)); else localStorage.clear()
    window.dispatchEvent(Object.assign(new Event('storage'), { key }))
    return flushPromises()
  }
  await other([{ id: home, name: 'home', path: personalFile }], 'another-key')
  expect(keyCard(w).exists()).toBe(false)
  await other([{ id: home, name: 'home', path: personalFile }])
  expect(keyCard(w).exists()).toBe(true)
  // Cleared by the app: nobody said that the key is safe.
  await other(null, null)
  expect(keyCard(w).exists()).toBe(true)
  await other([])
  expect(keyCard(w).exists()).toBe(false)
})

it('keeps the key’s place when Radio answers after the screen is gone', async () => {
  let answer!: (value: Record<string, unknown>) => void
  const fake = radio([], { network_init: () => new Promise(resolve => { answer = resolve }) })
  await start(await screen(fake), 'home')
  mounted.splice(0).forEach(item => item.unmount())
  answer({ ok: true, network: mine(), recovery_file: personalFile }); fake.lists.rows = [mine()]
  await flushPromises()
  expect(keyCard(await screen(fake)).exists()).toBe(true)
})

it('gives way to Join, and still has the key when Radio answers meanwhile', async () => {
  let answer!: (value: Record<string, unknown>) => void
  const fake = radio([], { network_init: () => new Promise(resolve => { answer = resolve }) })
  const w = await screen(fake)
  await start(w, 'home')
  await press(w, 'Join a network')
  expect(w.find('form input[type=radio]').exists()).toBe(false)
  answer({ ok: true, network: mine(), recovery_file: personalFile }); fake.lists.rows = [mine()]
  await flushPromises()
  await press(w, 'Cancel')
  expect(keyCard(w).exists()).toBe(true)
})

it('closes the form for Join when nothing was asked', async () => {
  const w = await screen(radio([mine()]))
  await press(w, 'Start')
  await press(w, 'Join a network')
  await press(w, 'Cancel')
  expect(w.find('form').exists()).toBe(false)
  expect(w.find('.network-list').exists()).toBe(true)
})

it.each(['', 'Home', '9lives', '-a', 'book club', 'a'.repeat(33), 'café'])('sends no name Radio would refuse: “%s”', async name => {
  const fake = radio()
  const w = await screen(fake)
  await start(w, name)
  expect(starts(fake)).toEqual([])
  expect(button(w, 'Start the network')!.attributes('disabled')).toBeDefined()
  expect(nameBox(w).attributes('aria-invalid')).toBe(String(name !== ''))
})

it('takes the longest name', async () => {
  const fake = radio()
  await start(await screen(fake), `a${'-9'.repeat(15)}z`)
  expect(starts(fake)).toHaveLength(1)
})

it('asks once, however often the person presses', async () => {
  let answer!: (value: Record<string, unknown>) => void
  const fake = radio([], { network_init: () => new Promise(resolve => { answer = resolve }) })
  const w = await screen(fake)
  await start(w, 'home')
  await w.get('form').trigger('submit'); await flushPromises()
  expect(starts(fake)).toHaveLength(1)
  expect(button(w, 'Starting…')!.attributes('disabled')).toBeDefined()
  expect(button(w, 'Cancel')!.attributes('disabled')).toBeDefined()
  expect(w.get('form fieldset').attributes('disabled')).toBeDefined()
  expect(nameBox(w).attributes('readonly')).toBeDefined()
  // The person looks at another tab, and Radio answers meanwhile.
  await press(w, 'Rooms')
  answer({ ok: true, network: mine(), recovery_file: personalFile }); fake.lists.rows = [mine()]
  await flushPromises()
  await press(w, 'Networks')
  expect(w.find('form').exists()).toBe(false)
  expect(keyCard(w).exists()).toBe(true)
})

it('shows the key at once, even where the networks can’t be read again', async () => {
  let gone = false
  const fake = radio([], { network_list: () => gone ? 'unreachable' : { ok: true, networks: [] }, network_init: () => { gone = true; return { ok: true, network: mine(), recovery_file: personalFile } } })
  const w = await screen(fake)
  await start(w, 'home')
  expect(keyCard(w).get<HTMLInputElement>('input[readonly]').element.value).toBe(personalFile)
  await keyCard(w).get('input[type=checkbox]').setValue(true)
  await press(w, 'Done')
  expect(keyCard(w).exists()).toBe(false)
  expect(w.find('.network-list').exists()).toBe(true)
  mounted.splice(0).forEach(item => item.unmount())
  expect(keyCard(await screen(radio([mine()]))).exists()).toBe(false)
})

const eight = () => [mine(), ...Array.from({ length: 8 }, (_, at) => network(id(String(at)), `net-${at}`, 'internal', at ? {} : { state: 'left' }))]
it('says that 8 networks are the most, before asking and when Radio says so', async () => {
  const fake = radio(eight())
  const w = await screen(fake)
  await start(w, 'book-club')
  expect(starts(fake)).toEqual([])
  expect(plain(w.get('[role=alert]').text())).toBe("This computer is in 8 networksThat's the most it can be in, besides your own computers. Leave one and delete what it keeps, then start this one.")
  const other = await screen(radio([mine()], { network_init: refusal('too many networks; at most 8 besides the personal one') }))
  await start(other, 'book-club')
  expect(other.get('[role=alert]').text()).toContain('This computer is in 8 networks')
})

it('starts the person’s own network beside 8 others', async () => {
  const fake = radio(eight().slice(1))
  const w = await screen(fake)
  await start(w, 'home')
  expect(starts(fake)).toEqual([{ name: 'home', scope: 'personal' }])
})

it('says which file an earlier recovery key waits in', async () => {
  const w = await screen(radio([], { network_init: refusal('a recovery key file is waiting to be moved') }))
  await start(w, 'home')
  expect(plain(w.get('[role=alert]').text())).toBe('An earlier recovery key is still hereSave the key in ~/.config/radio/recovery.key in your password manager and delete the file. Then start the network again.')
  // Not about the next try.
  await nameBox(w).setValue('house')
  expect(w.find('[role=alert]').exists()).toBe(false)
})

it.each([
  ['unreachable' as const, 'internal', 'Look for book-club in the list', '~/.config/radio/networks'],
  [{ ok: true }, 'external', 'Look for book-club in the list', '~/.config/radio/networks'],
  [{ ok: true, network: network(club, 'book-club', 'internal') }, 'internal', 'Look for book-club in the list', '~/.config/radio/networks'],
  ['unreachable' as const, 'personal', 'Look at Your computers in the list', '~/.config/radio/recovery.key'],
])('says that nobody can tell when Radio’s answer is lost', async (answer, scope, look, file) => {
  const fake = radio([], { network_init: answer })
  const w = await screen(fake)
  await start(w, 'book-club', scope)
  const said = plain(w.get('[role=alert]').text())
  expect(said).toContain("Radio's answer didn't arriveThe network may have started.")
  expect(said).toContain(`${look} before you try again.`)
  expect(said).toContain(file)
  expect(keyCard(w).exists()).toBe(false)
})

it('keeps saying where the key of a lost start would be, while the person types on', async () => {
  const fake = radio([mine()], { network_init: 'unreachable' })
  const w = await screen(fake)
  await start(w, 'book-club')
  // It did start, and it was the eighth.
  fake.lists.rows = eight()
  await nameBox(w).setValue('garden')
  await kind(w, 'external').setValue(true)
  await vi.advanceTimersByTimeAsync(5000); await flushPromises()
  const said = w.findAll('[role=alert]').map(item => plain(item.text())).join()
  expect(said).toContain('Look for book-club in the list')
  expect(said).toContain('~/.config/radio/networks')
  expect(said).toContain('This computer is in 8 networks')
})

it('keeps a lost start on the screen, over the list and the next start too, until the person closes it', async () => {
  const answers = ['unreachable' as const, 'unreachable' as const, refusal('the disk is full')]
  const fake = radio([mine()], { network_init: () => answers.shift() ?? 'unreachable' })
  const w = await screen(fake)
  const lost = () => w.findAll('[data-lost-start]').map(item => plain(item.text()).match(/Look for (\S+) in the list/)?.[1])
  await start(w, 'book-club')
  for (const name of ['garden', 'shed']) { await nameBox(w).setValue(name); await w.get('form').trigger('submit'); await flushPromises() }
  expect(starts(fake)).toHaveLength(3)
  expect(lost()).toEqual(['book-club', 'garden'])
  // It says to look in the list, so it is there as well.
  await press(w, 'Cancel')
  expect(w.find('.network-list').exists()).toBe(true)
  expect(lost()).toEqual(['book-club', 'garden'])
  await press(w, 'Rooms'); await press(w, 'Networks')
  await w.get('[data-lost-start] button[aria-label="Close"]').trigger('click')
  expect(lost()).toEqual(['garden'])
  // The same one twice says nothing new.
  await start(w, 'garden')
  expect(lost()).toEqual(['garden'])
})

it('never starts another kind when the person’s own network turns out to have started', async () => {
  const fake = radio([], { network_init: 'unreachable' })
  const w = await screen(fake)
  await start(w, 'home')
  fake.lists.rows = [mine()]
  await vi.advanceTimersByTimeAsync(5000); await flushPromises()
  expect(kind(w, 'personal').element.checked).toBe(true)
  await w.get('form').trigger('submit'); await flushPromises()
  expect(starts(fake)).toHaveLength(1)
})

it.each([
  ['already in a personal network', 'You have a network of your own computers already.'],
  ['not a network name', "Radio doesn't take this name."],
  ['the disk is full', 'Radio refused it: the disk is full'],
])('says why Radio refused: %s', async (error, said) => {
  const w = await screen(radio([], { network_init: refusal(error) }))
  await start(w, 'home')
  expect(w.get('[role=alert]').text()).toContain(said)
})

it('has no Start on a shared computer', async () => {
  const w = await screen(radio([], {}, true))
  expect(button(w, 'Start')).toBeUndefined()
  expect(button(w, 'Start a network')).toBeUndefined()
  expect(button(w, 'Join')).toBeDefined()
  expect(plain(w.text())).toContain('A shared computer, such as a home server, starts no network of its own. It joins other people\'s.')
})

it('says so where this turns out to be a shared computer only once the form is open', async () => {
  let shared = false
  const fake = radio([], { network_list: () => ({ ok: true, shared, networks: [] }) })
  const w = await screen(fake)
  await press(w, 'Start')
  shared = true
  await vi.advanceTimersByTimeAsync(5000); await flushPromises()
  expect(w.find('form').exists()).toBe(false)
  expect(w.text()).toContain('starts no network of its own')
  await press(w, 'Back to your networks')
  expect(w.find('.network-list').exists()).toBe(true)
})

it('keeps what was chosen and typed while the person looks at another tab', async () => {
  const w = await screen(radio([mine()]))
  await press(w, 'Start')
  await kind(w, 'external').setValue(true)
  await nameBox(w).setValue('book-club')
  await press(w, 'Rooms'); await press(w, 'Networks')
  expect(kind(w, 'external').element.checked).toBe(true)
  expect(nameBox(w).element.value).toBe('book-club')
})

it('forgets what was typed once it is cancelled', async () => {
  const w = await screen(radio([mine()]))
  await press(w, 'Start')
  await kind(w, 'external').setValue(true)
  await nameBox(w).setValue('book-club')
  await press(w, 'Cancel')
  await press(w, 'Start')
  expect(nameBox(w).element.value).toBe('')
  expect(kind(w, 'internal').element.checked).toBe(true)
})

it('copies the path, or lets the person do it', async () => {
  const written: string[] = []
  vi.stubGlobal('navigator', { clipboard: { writeText: async (text: string) => { written.push(text) } } })
  const w = await screen(radio())
  await start(w, 'home')
  await press(w, 'Copy the path')
  expect(written).toEqual([personalFile])
  vi.stubGlobal('navigator', {})
  await press(w, 'Copy the path')
  expect(button(w, 'Select the path and copy it')).toBeDefined()
})

it('writes its notices in the page’s own text colour, since a pale one can’t be read on them', async () => {
  const w = await screen(radio([mine()], { network_init: 'unreachable' }))
  await start(w, 'book-club')
  const notices = w.findAll('.alert')
  expect(notices).toHaveLength(2)
  for (const notice of notices) for (const part of [notice, ...notice.findAll('.alert-heading, .alert-description')]) expect(part.classes()).toContain('text-body')
})
