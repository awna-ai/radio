import { flushPromises, mount } from '@vue/test-utils'
import { afterEach, beforeEach, expect, it, vi } from 'vitest'
import { defineComponent } from 'vue'
import RadioScreen from '../src/RadioScreen.vue'
import { radioTransport } from '../src/transport'
import { useJoin, type Join } from '../src/views/useJoin'
import { fixtureTransport } from './fake-transport'

const words = { deliberations: 'Panels', deliberation: 'Panel', thisComputer: 'this computer', person: 'sam' }
const id = (letter: string) => letter.repeat(64)
const [home, riverside] = ['a', 'b'].map(id) as [string, string]
const network = (at: string, name: string, scope: string, extra = {}) => ({ id: at, name, scope, state: 'member', work_together: false, ...extra })
const secret = 'Q7'.repeat(21) + 'A'
const hints = (value: unknown) => Buffer.from(JSON.stringify(value)).toString('base64url')
const invite = (relays = ['https://relay.studio.example/']) => `rn1.${riverside}.${'0a9fe214'.repeat(8)}.${secret}.${hints({ relays })}`
const own = `rj1.${home}.${id('1')}.${secret}.${hints({ direct: ['192.0.2.4:7341'] })}`
const joined = (scope = 'external', extra = {}) => ({ ok: true, network: { ...network(riverside, 'riverside', scope), version: 3, founder: id('7') }, ...extra })
const waiting = { ok: true, waiting: true }
const refusal = (error: string) => ({ ok: false, error })
const mounted: ReturnType<typeof mount>[] = []
beforeEach(() => { localStorage.clear(); vi.useFakeTimers() })
afterEach(() => { mounted.splice(0).forEach(w => w.unmount()); vi.useRealTimers() })

type Overrides = Parameters<typeof fixtureTransport>[0]
function radio(join: NonNullable<Overrides>[string], networks: unknown[] = [network(home, 'home', 'personal')], shared = false) {
  return fixtureTransport({
    network_list: () => ({ ok: true, shared, networks }), computer_list: { ok: true, computers: [] },
    network_participant_list: { ok: true, network_participants: [] }, network_link_list: { ok: true, network_links: [], network_link_asks: [] },
    network_join: join,
  })
}
type Fake = ReturnType<typeof radio>
async function screen(fake: Fake, tab = 'networks') {
  const w = mount(RadioScreen, { props: { words, tab: tab as 'networks' }, global: { provide: { [radioTransport.key as symbol]: fake } } })
  mounted.push(w); await flushPromises(); return w
}
type Screen = Awaited<ReturnType<typeof screen>>
const plain = (text: string) => text.replace(/\s+/g, ' ')
const button = (w: Screen, text: string) => w.findAll('button').find(item => item.text() === text)
async function press(w: Screen, text: string) { expect(button(w, text), text).toBeDefined(); await button(w, text)!.trigger('click'); await flushPromises() }
const joins = (fake: Fake) => fake.calls.filter(call => call.op === 'network_join').map(call => call.request)
const input = (w: Screen, label: string) => w.get(`#${CSS.escape(w.findAll('label').find(item => item.text() === label)!.attributes('for')!)}`)
async function open(fake: Fake) { const w = await screen(fake); await press(w, 'Join a network'); return w }
async function join(fake: Fake, code = invite(), name = 'Jordan') {
  const w = await open(fake)
  await input(w, 'Invite code').setValue(code)
  if (w.text().includes('Your name in this network')) await input(w, 'Your name in this network').setValue(name)
  await w.get('form').trigger('submit'); await flushPromises()
  return w
}
async function minutes(count: number) { await vi.advanceTimersByTimeAsync(count * 60_000); await flushPromises() }

it('joins with the code and the name, and says that Radio asks whether the network is internal', async () => {
  const fake = radio(joined('external', { confirming: true }))
  const w = await open(fake)
  const before = fake.calls.filter(call => call.op === 'about').length
  await input(w, 'Invite code').setValue(` ${invite().slice(0, 40)}\n${invite().slice(40)} `)
  await input(w, 'Your name in this network').setValue('  Jordan ')
  await w.get('form').trigger('submit'); await flushPromises()
  expect(joins(fake)).toEqual([{ code: invite(), name: 'Jordan' }])
  const text = plain(w.text())
  expect(text).toContain('You joined “riverside”')
  expect(text).toContain('Radio asks you in its own alert')
  expect(text).toContain('It counts as external until you choose Change there')
  // Radio doesn't list it yet.
  expect(button(w, 'Show this network')).toBeUndefined()
  // The header counts the networks.
  expect(fake.calls.filter(call => call.op === 'about').length).toBeGreaterThan(before)
  await press(w, 'Back to your networks')
  await press(w, 'Join')
  expect(w.find('form').exists()).toBe(true)
})

it('asks without a name when none is typed', async () => {
  const fake = radio(waiting)
  const w = await join(fake, invite(), '   ')
  expect(joins(fake)).toEqual([{ code: invite() }])
  expect(w.text()).toContain("Whoever made the code sees this computer's key there.")
})

it('opens the form from the header on any tab, and from the list', async () => {
  const w = await screen(radio(waiting), 'rooms')
  await press(w, 'Join a network')
  expect(w.emitted('update:tab')).toEqual([['networks']])
  expect(w.find('form').exists()).toBe(true)
  await press(w, 'Cancel')
  expect(w.find('form').exists()).toBe(false)
  await press(w, 'Join')
  expect(w.find('form').exists()).toBe(true)
})

it('keeps the code out of sight, and out of the form once it is cancelled', async () => {
  const w = await open(radio(waiting))
  expect(input(w, 'Invite code').attributes()).toMatchObject({ type: 'password', autocomplete: 'one-time-code' })
  await input(w, 'Invite code').setValue(invite())
  await input(w, 'Your name in this network').setValue('Jordan')
  expect(w.html()).not.toContain(secret)
  await press(w, 'Cancel')
  await press(w, 'Join a network')
  expect((input(w, 'Invite code').element as HTMLInputElement).value).toBe('')
  expect((input(w, 'Your name in this network').element as HTMLInputElement).value).toBe('')
})

it('says who made the code and which relay it goes through, before anything is sent', async () => {
  const fake = radio(waiting)
  const w = await open(fake)
  await input(w, 'Invite code').setValue(invite(['https://relay.studio.example/', 'https://second.example:8443/radio']))
  const text = plain(w.get('form').text())
  expect(text).toContain('0a9fe2140a9fe214')
  expect(text).toContain('relay.studio.example, second.example:8443')
  expect(text).toContain('A network you join counts as external')
  expect(joins(fake)).toEqual([])
})

it.each(['nonsense', invite().slice(0, -30), invite(['http://relay.studio.example/']), invite(['https://a.example/$(id)x', 'https://b_ad/'])])('doesn’t send what isn’t a whole code: %s', async code => {
  const fake = radio(waiting)
  const w = await open(fake)
  expect(w.text()).not.toContain('whole invite code')
  await input(w, 'Invite code').setValue(code)
  expect(w.text()).toContain("This isn't a whole invite code")
  await w.get('form').trigger('submit'); await flushPromises()
  expect(joins(fake)).toEqual([])
})

it('warns that a personal code makes this computer one of its maker’s, and sends no name with it', async () => {
  const fake = radio({ ok: true, network: { ...network(home, 'home', 'personal'), version: 1, founder: id('7') } }, [])
  const w = await open(fake)
  await input(w, 'Your name in this network').setValue('Jordan')
  await input(w, 'Invite code').setValue(own)
  expect(w.text()).not.toContain('Your name in this network')
  expect(w.get('.alert-warning').text()).toContain('Use the code only if you made it on another computer of yours')
  expect(w.get('.alert-warning').text()).toContain('1'.repeat(16))
  expect(button(w, 'Join')).toBeUndefined()
  await w.get('form').trigger('submit'); await flushPromises()
  expect(joins(fake)).toEqual([{ code: own }])
  expect(plain(w.text())).toContain('This computer is one of the computers in “home” now')
  expect(w.text()).not.toContain('external')
})

it('waits to be let in, and asks again with the same code and name, ever more seldom', async () => {
  const fake = radio(waiting)
  const w = await join(fake)
  expect(w.text()).toContain('Waiting to be let in')
  expect(w.text()).toContain('Whoever made the code sees the name you gave')
  expect(plain(w.text())).toContain('If you close it or stop asking, the network keeps your request')
  expect(w.find('form').exists()).toBe(false)
  expect(w.html()).not.toContain(secret)
  for (const [wait, asked] of [[1, 2], [2, 3], [4, 4], [8, 5], [15, 6], [15, 7]] as const) {
    await minutes(wait - 0.1); expect(joins(fake)).toHaveLength(asked - 1)
    await minutes(0.1); expect(joins(fake)).toHaveLength(asked)
  }
  expect(joins(fake)).toEqual(Array(7).fill({ code: invite(), name: 'Jordan' }))
})

it('goes on waiting on another tab, and is in once somebody lets it in', async () => {
  let answer: Record<string, unknown> = waiting
  const networks = [network(home, 'home', 'personal')]
  const fake = radio(() => answer, networks)
  const w = await join(fake)
  await w.setProps({ tab: 'status' }); await flushPromises()
  answer = joined(); networks.push(network(riverside, 'riverside', 'external'))
  await minutes(1)
  expect(joins(fake)).toHaveLength(2)
  await w.setProps({ tab: 'networks' }); await flushPromises()
  expect(w.text()).toContain('You joined “riverside”')
  await press(w, 'Show this network')
  expect(w.get('.network-page .card-title').text()).toContain('riverside')
  expect(button(w, 'Join')).toBeDefined()
  await minutes(60)
  expect(joins(fake)).toHaveLength(2)
})

it('shows that it waits beside the list, once the person looks at something else', async () => {
  const fake = radio(waiting)
  const w = await join(fake)
  await press(w, 'Back to your networks')
  expect(w.find('.network-list').exists()).toBe(true)
  await press(w, 'Waiting to be let in')
  expect(w.text()).toContain('Ask again now')
  const now = button(w, 'Ask again now')!.element
  now.click(); now.click(); await flushPromises()
  expect(joins(fake)).toHaveLength(2)
  // The ask that was due after a minute is the one the person made.
  await minutes(1.5)
  expect(joins(fake)).toHaveLength(2)
  await press(w, 'Stop asking')
  await minutes(60)
  expect(joins(fake)).toHaveLength(2)
  expect(w.text()).not.toContain('Waiting to be let in')
})

it('starts over after it was stopped, and asks nothing by itself before the person joins again', async () => {
  const fake = radio(waiting)
  const w = await join(fake)
  await minutes(1)
  await press(w, 'Stop asking')
  await press(w, 'Join')
  await input(w, 'Invite code').setValue(invite())
  await minutes(60)
  expect(joins(fake)).toHaveLength(2)
  await w.get('form').trigger('submit'); await flushPromises()
  await minutes(1)
  expect(joins(fake)).toHaveLength(4)
})

it('goes on waiting when nobody answers, and says so', async () => {
  const answers: (Record<string, unknown> | 'unreachable')[] = [waiting, refusal('the computer could not be reached'), 'unreachable', refusal('the computer did not answer'), refusal('the join was refused')]
  const fake = radio(() => answers.shift()!)
  const w = await join(fake)
  expect(w.text()).not.toContain('last time')
  for (const wait of [1, 2, 4]) {
    await minutes(wait)
    expect(w.text()).toContain('Waiting to be let in')
    expect(plain(w.text())).toContain('nobody answered last time')
  }
  await minutes(8)
  expect(w.text()).not.toContain('Waiting to be let in')
  expect(plain(w.get('form').text())).toContain('The computer that made this code refused')
  await minutes(60)
  expect(joins(fake)).toHaveLength(5)
})

it('says why a network on somebody else’s relay can’t be joined yet', async () => {
  const w = await join(radio(refusal('a relay this network uses is not marked as yours')), invite(['https://relay.toolshare.example/$(id)']))
  const text = plain(w.get('.alert-warning').text())
  expect(text).toContain("Not yet: a relay that isn't marked as yours")
  expect(text).toContain('relay.toolshare.example')
  expect(text).toContain("once Radio's outside security review is done")
  // The person may paste the command, and whoever made the code chose the address.
  expect(w.get('.alert-warning code').text()).toBe('radio network relay known <address>')
  expect(w.text()).not.toContain('$(id)')
  await input(w, 'Invite code').setValue(invite())
  expect(w.find('.alert-warning').exists()).toBe(false)
})

it('says when this computer is in as many networks as it can be, but still joins the person’s own', async () => {
  const eight = Array.from({ length: 8 }, (_, i) => network(id(String(i)), `net-${i}`, i % 2 ? 'internal' : 'external', i ? {} : { state: 'left' }))
  const fake = radio(joined(), eight)
  const w = await open(fake)
  expect(plain(w.get('.alert-danger').text())).toContain('Leave one first, then delete it here, on its page: one you left counts until then.')
  await input(w, 'Invite code').setValue(invite())
  expect(button(w, 'Join')!.attributes('disabled')).toBeDefined()
  await w.get('form').trigger('submit'); await flushPromises()
  expect(joins(fake)).toEqual([])
  await input(w, 'Invite code').setValue(own)
  await w.get('form').trigger('submit'); await flushPromises()
  expect(joins(fake)).toHaveLength(1)
  const seven = await open(radio(joined(), [network(home, 'home', 'personal'), ...eight.slice(1)]))
  expect(seven.find('.alert-danger').exists()).toBe(false)
})

it('offers a shared computer no form', async () => {
  const w = await open(radio(joined(), [network(home, 'home', 'personal')], true))
  expect(w.find('form').exists()).toBe(false)
  expect(w.text()).toContain('radio network join --shared')
})

it.each([
  ['unreachable' as const, 'It may have asked or joined all the same'],
  [{ ok: true }, "Radio's answer couldn't be read"],
  [{ ok: true, network: { id: riverside } }, "Radio's answer couldn't be read"],
  [refusal('already a member of that network'), 'This computer is in that network already'],
])('says what became of a join that failed: %j', async (answer, said) => {
  const fake = radio(answer)
  const w = await join(fake)
  expect(w.get('form').text()).toContain(said)
  expect((input(w, 'Invite code').element as HTMLInputElement).value).toBe(invite())
  await minutes(60)
  expect(joins(fake)).toHaveLength(1)
  await input(w, 'Your name in this network').setValue('Jo')
  expect(w.get('form').text()).not.toContain(said)
})

it('sends one ask at a time', async () => {
  let answer!: (value: Record<string, unknown>) => void
  const fake = radio(() => new Promise<Record<string, unknown>>(resolve => { answer = resolve }))
  const w = await join(fake)
  expect(button(w, 'Joining…')!.attributes('disabled')).toBeDefined()
  expect(button(w, 'Cancel')!.attributes('disabled')).toBeDefined()
  await w.get('form').trigger('submit')
  expect(joins(fake)).toHaveLength(1)
  answer(waiting); await flushPromises()
  expect(w.text()).toContain('Waiting to be let in')
})

it('says nothing of an alert that Radio doesn’t show, and draws a network’s name as text', async () => {
  const answer = joined('external')
  answer.network.name = '<b>bold</b>'
  const w = await join(radio(answer))
  expect(w.find('b').exists()).toBe(false)
  expect(w.text()).toContain('You joined “<b>bold</b>”')
  expect(w.text()).toContain("It counts as external here, and Radio isn't asking you")
  expect(plain(w.text())).toContain("say so on this network's page, under How you treat this network: until then")
  expect(w.text()).not.toContain('radio network scope')
  expect(w.text()).not.toContain('in its own alert')
})

it('forgets the code once this computer is in, and with the screen', async () => {
  const answers: Record<string, unknown>[] = [joined(), waiting]
  const fake = radio(() => answers.shift()!)
  let one!: Join
  const w = mount(defineComponent({ setup() { one = useJoin(fake, () => {}); return () => null } }))
  one.code = invite(); one.name = 'Jordan'
  one.start(); await flushPromises()
  expect([one.code, one.name]).toEqual(['', ''])
  one.code = invite()
  one.start(); await flushPromises()
  expect(one.waiting).toBe(true)
  w.unmount()
  expect(one.code).toBe('')
  expect(vi.getTimerCount()).toBe(0)
})

it('asks no more once the screen is gone, whatever is still on its way', async () => {
  let answer!: (value: Record<string, unknown>) => void
  const fake = radio(() => new Promise<Record<string, unknown>>(resolve => { answer = resolve }))
  const w = await join(fake)
  w.unmount(); mounted.splice(0)
  answer(waiting); await flushPromises()
  expect(vi.getTimerCount()).toBe(0)
  expect(JSON.stringify({ ...localStorage })).not.toContain(secret)
})

it('forgets the code when a refusal comes while the person looks at something else, and says so', async () => {
  const answers = [waiting, refusal('the join was refused')]
  const w = await join(radio(() => answers.shift()!))
  await press(w, 'Back to your networks')
  await minutes(1)
  await press(w, 'The join ended')
  expect(w.get('form').text()).toContain('The computer that made this code refused')
  expect((input(w, 'Invite code').element as HTMLInputElement).value).toBe('')
  await press(w, 'Cancel')
  expect(button(w, 'Join')).toBeDefined()
  // Another tab is something else too.
  answers.push(waiting, refusal('the join was refused'))
  await press(w, 'Join')
  await input(w, 'Invite code').setValue(invite())
  await w.get('form').trigger('submit'); await flushPromises()
  await w.setProps({ tab: 'status' }); await minutes(1)
  await w.setProps({ tab: 'networks' }); await flushPromises()
  expect(w.get('form').text()).toContain('The computer that made this code refused')
  expect((input(w, 'Invite code').element as HTMLInputElement).value).toBe('')
})

it('goes on with a join put out of sight before Radio has answered it', async () => {
  let answer!: (value: Record<string, unknown>) => void
  let answers = 0
  const fake = radio(() => answers++ ? waiting : new Promise<Record<string, unknown>>(resolve => { answer = resolve }))
  let listed!: () => void
  const slow = { ...fake, call: (op: string, request?: Record<string, unknown>) => op === 'network_list' && answers ? new Promise(resolve => { listed = () => resolve(fake.call(op, request)) }) : fake.call(op, request) }
  const w = mount(RadioScreen, { props: { words, tab: 'networks' }, global: { provide: { [radioTransport.key as symbol]: slow } } })
  mounted.push(w); await flushPromises()
  await press(w, 'Join a network')
  await input(w, 'Invite code').setValue(invite())
  await input(w, 'Your name in this network').setValue('Jordan')
  await w.get('form').trigger('submit'); await flushPromises()
  await w.setProps({ tab: 'status' }); await w.setProps({ tab: 'networks' }); await flushPromises()
  expect(w.text()).toContain('Loading networks…')
  await press(w, 'Back to your networks')
  answer(waiting); listed(); await flushPromises()
  await minutes(1)
  expect(joins(fake)).toEqual(Array(2).fill({ code: invite(), name: 'Jordan' }))
})

it('says beside the list that this computer is in, when that came while the person looked at something else', async () => {
  const answers = [waiting, joined()]
  const w = await join(radio(() => answers.shift()!))
  await press(w, 'Back to your networks')
  await minutes(1)
  await press(w, 'You joined a network')
  expect(w.text()).toContain('You joined “riverside”')
})

it('doesn’t go on once it was told to stop or the screen is gone, though an ask fails after that', async () => {
  let answer!: (value: Record<string, unknown>) => void
  let answers = 0
  const fake = radio(() => answers++ ? new Promise<Record<string, unknown>>(resolve => { answer = resolve }) : waiting)
  let one!: Join
  const w = mount(defineComponent({ setup() { one = useJoin(fake, () => {}); return () => null } }))
  one.code = invite()
  one.start(); await flushPromises()
  void one.ask()
  // Too late to stop this one, which Radio may be sending: the button is off until it is answered.
  one.stop()
  expect(one.waiting).toBe(true)
  w.unmount()
  answer(refusal('the computer did not answer')); await flushPromises()
  expect(vi.getTimerCount()).toBe(0)
})

it('holds the form until Radio has said what this computer is', async () => {
  let list: Record<string, unknown> | 'unreachable' = refusal('the network store is busy')
  const fake = fixtureTransport({ network_list: () => list })
  const w = await open(fake)
  expect(w.find('form').exists()).toBe(false)
  expect(w.text()).toContain("Your networks can't be shown: the network store is busy")
  list = { ok: true, shared: false, networks: [] }
  await minutes(0.1)
  expect(w.find('form').exists()).toBe(true)
})
