import { flushPromises, mount } from '@vue/test-utils'
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import RadioScreen from '../src/RadioScreen.vue'
import { radioTransport } from '../src/transport'
import { fixtureTransport } from './fake-transport'

const words = { deliberations: 'Panels', deliberation: 'Panel', thisComputer: 'this computer', person: 'sam' }
const id = (letter: string) => letter.repeat(64)
const [studio, makers] = ['b', 'c'].map(id) as [string, string]
const [mine, lee, twin, wren, maple] = ['2', '3', '4', '5', '6'].map(id) as [string, string, string, string, string]
type Row = Record<string, unknown>
const network = (at: string, name: string, extra: Row = {}): Row => ({ id: at, name, scope: 'internal', state: 'member', work_together: false, admits: true, ...extra })
const participant = (key: string, name?: string, extra: Row = {}) => ({ fingerprint: key.slice(0, 16), ...(name === undefined ? {} : { name }), ...extra })
const person = (key: string, name?: string, extra: Row = {}) => ({ computer: key, ...(key === mine ? { own: true } : {}), participant: participant(key, name, extra) })
const asking = (key: string, name?: string, extra: Row = {}) => ({ id: key, name: `m-${key.slice(0, 30)}`, state: 'pending', trusted: false, last_seen: null, participant: participant(key, name), ...extra })
const code = (relays: string[]) => ['rn1', studio, mine, 'c2VjcmV0', btoa(JSON.stringify({ relays })).replaceAll('+', '-').replaceAll('/', '_').replaceAll('=', '')].join('.')
const mounted: ReturnType<typeof mount>[] = []
beforeEach(() => { localStorage.clear(); vi.useFakeTimers({ now: 1_700_000_000_000 }) })
afterEach(() => { mounted.splice(0).forEach(w => w.unmount()); vi.useRealTimers(); vi.unstubAllGlobals() })

/** A Radio that does what it is asked, for one network and whoever asks to join it. */
function radio(overrides: Parameters<typeof fixtureTransport>[0] = {}, rows: Row[] = [network(studio, 'studio')]) {
  const state = { rows, people: [person(mine, 'Jordan'), person(wren, 'Wren')], asking: [] as Row[], codes: [] as Row[], relays: ['https://relay.example/'] }
  const set = (key: unknown, change: Row) => { state.asking = state.asking.map(one => one.id === key ? { ...one, ...change } : one) }
  const vouch = (key: unknown, by?: string) => {
    state.people = state.people.map(one => one.computer === key ? { ...one, participant: { ...one.participant, vouched_by: by } as any } : one)
    return { ok: true, network_participant: state.people.find(one => one.computer === key) }
  }
  const fake = fixtureTransport({
    network_list: () => ({ ok: true, shared: false, networks: state.rows }),
    computer_list: { ok: true, computers: [] },
    network_participant_list: () => ({ ok: true, network_participants: state.people }),
    network_link_list: { ok: true, network_links: [], network_link_asks: [] },
    network_left_list: { ok: true, left_networks: [] },
    network_computer_list: () => ({ ok: true, computers: state.asking }),
    network_computer_accept: request => { set(request?.computer, { state: 'accepted', participant: undefined }); state.people.push(person(String(request?.computer), 'Lee Park')); return { ok: true, delivered: 1 } },
    network_computer_block: request => { set(request?.computer, { state: 'blocked' }); return { ok: true } },
    network_code_create: request => { state.codes.push({ id: 'code-1', created: 1_700_000_000, expires_at: 1_700_000_000 + Number(request?.ttl), uses: request?.uses }); return { ok: true, code: code(state.relays), code_id: 'code-1', expires_at: 1_700_000_000 + Number(request?.ttl) } },
    network_code_list: () => ({ ok: true, codes: state.codes }),
    network_code_revoke: request => { state.codes = state.codes.filter(one => one.id !== request?.id); return { ok: true, removed: 1 } },
    network_vouch: request => vouch(request?.computer, mine),
    network_vouch_remove: request => vouch(request?.computer),
    ...overrides,
  })
  return { ...fake, state }
}
type Fake = ReturnType<typeof radio>
async function screen(fake: Fake, name = 'studio') {
  const w = mount(RadioScreen, { attachTo: document.body, props: { words, tab: 'networks' }, global: { provide: { [radioTransport.key as symbol]: fake } } })
  mounted.push(w); await flushPromises()
  await w.findAll('.network-list .list-group-item').find(item => item.text().includes(name))!.trigger('click'); await flushPromises()
  return w
}
type Screen = Awaited<ReturnType<typeof screen>>
const buttons = (w: Screen) => w.findAll('button').map(item => item.text())
const button = (w: Screen, text: string) => w.findAll('button').find(item => item.text() === text)!
async function press(w: Screen, text: string) { await button(w, text).trigger('click'); await flushPromises() }
async function wait(ms: number) { await vi.advanceTimersByTimeAsync(ms); await flushPromises() }
const sent = (fake: Fake, op: string) => fake.calls.filter(call => call.op === op).map(call => call.request)
const plain = (text: string) => text.replace(/[\u2068\u2069]/g, '').replace(/\s+/g, ' ').trim()
const says = (w: Screen) => plain(w.text())
const refuse = (error: string) => ({ ok: false, error })

describe('who is asked', () => {
  it('offers a code and a vouch only where this computer lets others in', async () => {
    const fake = radio({}, [network(studio, 'studio'), network(makers, 'makers', { admits: false })])
    const w = await screen(fake)
    expect(buttons(w)).toContain('Invite code')
    expect(sent(fake, 'network_computer_list')).toEqual([{ network: studio }])
    expect(sent(fake, 'network_code_list')).toEqual([])
    await w.findAll('.network-list .list-group-item').find(item => item.text().includes('makers'))!.trigger('click'); await flushPromises()
    expect(buttons(w)).not.toContain('Invite code')
    expect(says(w)).toContain('Only the founder of makers, and whoever the founder chose for it, can invite people and let them in.')
    expect(buttons(w)).not.toContain('Vouch')
    await wait(20_000)
    // The page that is gone reads nothing more.
    expect(sent(fake, 'network_computer_list').filter(request => request?.network === studio)).toHaveLength(1)
  })

  it('says so when Radio doesn’t tell whether this computer lets others in, and never takes that for a no', async () => {
    const w = await screen(radio({}, [network(studio, 'studio', { admits: undefined })]))
    expect(buttons(w)).not.toContain('Invite code')
    expect(says(w)).toContain("Radio doesn't say whether this computer lets people into studio.")
    expect(says(w)).not.toContain('Only the founder')
  })
})

describe('an invite code', () => {
  it('is made for one person and half an hour unless the person says otherwise', async () => {
    const fake = radio()
    const w = await screen(fake)
    await press(w, 'Invite code')
    expect(sent(fake, 'network_code_create')).toEqual([])
    await press(w, 'Make a code')
    expect(sent(fake, 'network_code_create')).toEqual([{ network: studio, ttl: 1800, uses: 1 }])
    expect(w.get('.invite-code').text()).toBe(code(['https://relay.example/']))
    expect(says(w)).toContain('Radio shows this code only now.')
    // Who may read it, and what it gives them.
    expect(says(w)).toContain('Send it like a password')
    expect(says(w)).toContain('Whoever has it can ask to join')
    expect(says(w)).toContain('nobody is in until you let them in here')
    expect(says(w)).toContain('relay.example')
  })

  it('takes how many people may use it and for how long', async () => {
    const fake = radio()
    const w = await screen(fake)
    await press(w, 'Invite code')
    const uses = w.get<HTMLInputElement>('input[type=number]')
    for (const wrong of ['0', '1001', '2.5', '']) {
      await uses.setValue(wrong)
      expect(button(w, 'Make a code').attributes('disabled'), wrong).toBeDefined()
      await w.get('.invite-form').trigger('submit'); await flushPromises()
    }
    expect(sent(fake, 'network_code_create')).toEqual([])
    await uses.setValue('12')
    await w.get('.invite-form select').setValue('86400')
    expect(says(w)).toContain('Each of them still waits until you let them in.')
    await press(w, 'Make a code')
    expect(sent(fake, 'network_code_create')).toEqual([{ network: studio, ttl: 86400, uses: 12 }])
  })

  it('goes on working after the page is left, and is no longer shown', async () => {
    const fake = radio()
    const w = await screen(fake)
    await press(w, 'Invite code'); await press(w, 'Make a code')
    await press(w, 'Done')
    expect(w.find('.invite-code').exists()).toBe(false)
    await press(w, 'Invite code'); await press(w, 'Make a code')
    w.unmount(); mounted.pop(); await flushPromises()
    expect(sent(fake, 'network_code_revoke')).toEqual([])
  })

  it('is cancelled when nobody saw it: the page was gone before Radio answered', async () => {
    let answer!: (value: Row) => void
    const fake = radio({ network_code_create: () => new Promise<Row>(resolve => { answer = resolve }) })
    const w = await screen(fake)
    await press(w, 'Invite code'); await press(w, 'Make a code')
    w.unmount(); mounted.pop()
    answer({ ok: true, code: code([]), code_id: 'code-9', expires_at: 1_700_001_800 }); await flushPromises()
    expect(sent(fake, 'network_code_revoke')).toEqual([{ network: studio, id: 'code-9' }])
  })

  it('is cancelled when Radio’s answer came without its text', async () => {
    const fake = radio({ network_code_create: { ok: true, code_id: 'code-1', expires_at: 1_700_001_800 } })
    const w = await screen(fake)
    await press(w, 'Invite code'); await press(w, 'Make a code')
    expect(w.find('.invite-code').exists()).toBe(false)
    expect(sent(fake, 'network_code_revoke')).toEqual([{ network: studio, id: 'code-1' }])
  })

  it('stays on screen while Radio can’t say for a moment whether this computer lets others in', async () => {
    const fake = radio()
    const w = await screen(fake)
    await press(w, 'Invite code'); await press(w, 'Make a code')
    fake.state.rows = [network(studio, 'studio', { admits: undefined })]
    await wait(5_000)
    expect(w.find('.invite-code').exists()).toBe(true)
    fake.state.rows = [network(studio, 'studio', { admits: false })]
    await wait(5_000)
    expect(w.find('.invite-code').exists()).toBe(false)
  })

  it('goes away here once nobody else can ask with it', async () => {
    const fake = radio()
    const w = await screen(fake)
    await press(w, 'Invite code'); await w.get('input[type=number]').setValue(2); await press(w, 'Make a code')
    expect(says(w)).toContain('2 people can still ask with it.')
    fake.state.codes = [{ ...fake.state.codes[0], uses: 1 }]
    await wait(10_000)
    expect(says(w)).toContain('1 person can still ask with it.')
    fake.state.codes = []
    await wait(10_000)
    expect(w.find('.invite-code').exists()).toBe(false)
    expect(says(w)).toContain('Nobody else can ask with that code: it was used or cancelled.')
    // The button that had the keyboard is gone.
    expect(document.activeElement).toBe(w.get('input[type=number]').element)
  })

  it('stays when a list asked for before it was made comes after', async () => {
    let old!: (value: Row) => void
    const lists: unknown[] = [new Promise<Row>(resolve => { old = resolve })]
    const fake = radio({ network_code_list: () => (lists.shift() ?? { ok: true, codes: fake.state.codes }) as Row })
    const w = await screen(fake)
    await press(w, 'Invite code'); await press(w, 'Make a code')
    old({ ok: true, codes: [] }); await flushPromises()
    expect(w.find('.invite-code').exists()).toBe(true)
  })

  it('stays when the codes can’t be read, which says nothing of it', async () => {
    const w = await screen(radio({ network_code_list: refuse('the network store is busy') }))
    await press(w, 'Invite code'); await press(w, 'Make a code')
    await wait(20_000)
    expect(w.find('.invite-code').exists()).toBe(true)
    expect(says(w)).toContain('1 person can still ask with it.')
  })

  it('goes away here once it ran out', async () => {
    const fake = radio({ network_code_create: () => { fake.state.codes = [{ id: 'code-1', created: 1, expires_at: 1_700_000_065, uses: 1 }]; return { ok: true, code: code([]), code_id: 'code-1', expires_at: 1_700_000_065 } } })
    const w = await screen(fake)
    await press(w, 'Invite code'); await press(w, 'Make a code')
    await wait(64_000)
    expect(w.find('.invite-code').exists()).toBe(true)
    // At once, not at the next read ten seconds after the last.
    await wait(1_000)
    expect(w.find('.invite-code').exists()).toBe(false)
    expect(says(w)).toContain('That code ran out.')
  })

  it('says that nobody can join with one that names no relay', async () => {
    const fake = radio()
    fake.state.relays = []
    const w = await screen(fake)
    await press(w, 'Invite code'); await press(w, 'Make a code')
    expect(w.get('[role=alert]').text()).toContain('no relay yet, so nobody can join with this code')
  })

  it('can be cancelled as long as it is open, one made elsewhere too', async () => {
    const fake = radio()
    fake.state.codes = [{ id: 'old', name: 'for the choir', created: 1, expires_at: 1_700_003_600, uses: 3 }]
    const w = await screen(fake)
    await press(w, 'Invite code')
    expect(says(w)).toContain('“for the choir”')
    expect(says(w)).toContain('3 people can still ask with it. Runs out in 1 hour.')
    await press(w, 'Cancel this code')
    expect(sent(fake, 'network_code_revoke')).toEqual([{ network: studio, id: 'old' }])
    expect(says(w)).not.toContain('for the choir')
  })

  it('leaves the made code on screen when it could not be cancelled, and takes it away when it was', async () => {
    const answers: Row[] = [refuse('the network store is busy')]
    const fake = radio({ network_code_revoke: () => answers.shift() ?? { ok: true, removed: 1 } })
    const w = await screen(fake)
    await press(w, 'Invite code'); await press(w, 'Make a code')
    await press(w, 'Cancel this code')
    expect(w.find('.invite-code').exists()).toBe(true)
    expect(w.get('.invalid-feedback').text()).toContain('the network store is busy')
    fake.state.codes = []
    await press(w, 'Cancel this code')
    expect(w.find('.invite-code').exists()).toBe(false)
  })

  it('says why Radio made none', async () => {
    const w = await screen(radio({ network_code_create: refuse('too many open join codes') }))
    await press(w, 'Invite code'); await press(w, 'Make a code')
    expect(w.get('.invalid-feedback').text()).toBe('64 codes are open here, the most there can be. Cancel one first.')
  })
})

describe('a computer that lets nobody in', () => {
  it('gets no form back by itself once it lets people in again', async () => {
    const fake = radio(); const w = await screen(fake)
    await press(w, 'Invite code')
    fake.state.rows = [network(studio, 'studio', { admits: false })]; await wait(5_000)
    fake.state.rows = [network(studio, 'studio')]; await wait(5_000)
    expect(buttons(w)).toContain('Invite code'); expect(buttons(w)).not.toContain('Make a code')
  })

  it('says no more of a code it couldn’t cancel once that code is gone', async () => {
    const fake = radio({ network_code_revoke: refuse('the network store is busy') }, [network(studio, 'studio', { admits: false })])
    fake.state.codes = [{ id: 'old', created: 1, expires_at: 1_700_003_600, uses: 1 }]
    const w = await screen(fake)
    await press(w, 'Cancel this code'); expect(says(w)).toContain('the network store is busy')
    fake.state.codes = []; await wait(10_000)
    expect(says(w)).not.toContain('the network store is busy')
  })

  it('can still cancel a code and refuse who asked with one', async () => {
    const fake = radio({}, [network(studio, 'studio', { admits: false })])
    fake.state.codes = [{ id: 'old', created: 1, expires_at: 1_700_003_600, uses: 1 }]; fake.state.asking = [asking(lee, 'Lee Park')]
    const w = await screen(fake)
    expect(says(w)).toContain('Only the founder of studio')
    expect(says(w)).toContain("this computer can't let them in")
    expect(buttons(w)).not.toContain('Let in'); expect(buttons(w)).not.toContain('Make a code')
    await press(w, 'Refuse'); await press(w, 'Cancel this code')
    expect(sent(fake, 'network_computer_block')).toEqual([{ network: studio, computer: lee }])
    expect(sent(fake, 'network_code_revoke')).toEqual([{ network: studio, id: 'old' }])
    await press(w, 'Show the one refused here')
    expect(buttons(w)).not.toContain('Let in after all')
  })
})

describe('somebody who asks to join', () => {
  const waits = (rows: Row[], overrides = {}) => { const fake = radio(overrides); fake.state.asking = rows; return fake }

  it('is let in with a second click, by the key that was shown', async () => {
    const fake = waits([asking(lee, 'Lee Park')])
    const w = await screen(fake)
    expect(says(w)).toContain('Waiting to be let in')
    expect(says(w)).toContain('“Lee Park”')
    expect(w.get('.asking').text()).toContain(lee.slice(0, 16))
    expect(w.get('.asking').text()).toContain('unverified')
    await press(w, 'Let in')
    expect(sent(fake, 'network_computer_accept')).toEqual([])
    expect(says(w)).toContain('Ask them first')
    await press(w, 'Let “Lee Park” in')
    expect(sent(fake, 'network_computer_accept')).toEqual([{ network: studio, computer: lee }])
    expect(w.find('.asking').exists()).toBe(false)
    expect(says(w)).toContain('3 computers')
  })

  it('stays in the list when an answer from before comes only now', async () => {
    let slow: Promise<void> | undefined
    const fake = waits([asking(lee, 'Lee Park')], { network_participant_list: async () => { const people = [...fake.state.people]; await slow; return { ok: true, network_participants: people } } })
    const w = await screen(fake)
    let answer = () => {}
    slow = new Promise(done => { answer = done })
    await wait(60_000)
    await press(w, 'Let in'); await press(w, 'Let “Lee Park” in')
    slow = undefined; answer(); await flushPromises()
    expect(says(w)).toContain('3 computers')
  })

  it('stays out when the person thinks again', async () => {
    const fake = waits([asking(lee)])
    const w = await screen(fake)
    await press(w, 'Let in')
    expect(buttons(w)).toContain('Let this computer in')
    await press(w, 'Not now')
    expect(buttons(w)).toContain('Let in')
    expect(sent(fake, 'network_computer_accept')).toEqual([])
  })

  it('is told from somebody else with the code by what their own screen says', async () => {
    const w = await screen(waits([asking(lee, 'Lee Park')])); await press(w, 'Let in')
    expect(says(w)).toContain("Ask them first, in a call or another way you trust, whether Radio says on their screen that they wait to be let in, and which name they gave, letter for letter. Somebody else who got hold of the code can ask under the same name, and nothing here proves yet whose an ask is.")
    // Never to refuse one to find out: a Radio asks with one key for each network, and a refused one stays refused with any new code.
    expect(says(w)).toContain("If Radio refused them, or you aren't sure, let nobody in yet:")
    expect(w.findAll('.asking .unsure > span').map(step => plain(step.text()))).toEqual([
      '1. Cancel the codes that still work, under Invite code. Wait ten seconds, then note the fingerprint of each one that waits here.',
      '2. Make a new code for one person, send it another way, and have them join with it. If their screen still waits, they press Stop asking first.',
      "3. If one with a fingerprint you haven't noted asks here then, only that one is theirs, as long as nobody else got the new code.",
      "4. Once their screen says again that they wait, give this list half a minute. While it can't be read, let nobody in. If no new fingerprint has come by then, theirs is one you noted. If only one waits here, it is that one. Otherwise have somebody else who lets people in make them a code.",
    ])
    expect(says(w)).not.toContain('More than one')
  })

  it('may look like another that waits, or have given no name', async () => {
    const more = "whose an ask is. More than one computer waits here, and names can look or sound the same. If Radio refused them"
    const w = await screen(waits([asking(lee, 'Lee Park'), asking(maple, 'Lee P\u0430rk')])); await press(w, 'Let in')
    expect(says(w)).toContain(more)
    // One that was refused waits no more.
    const one = await screen(waits([asking(lee), asking(maple, 'Lee Park', { state: 'blocked' })])); await press(one, 'Let in')
    expect(says(one)).toContain('that they wait to be let in, and whether they gave no name. Somebody else')
    expect(says(one)).toContain('whose an ask is. If Radio refused them')
    expect(says(one)).not.toContain('More than one')
  })

  it('is let in after a refusal only if the person knows it is theirs, and then has to join again', async () => {
    const w = await screen(waits([asking(lee, 'Lee Park', { state: 'blocked' })]))
    await press(w, 'Show the one refused here'); await press(w, 'Let in after all')
    expect(says(w)).toContain("Do it only if you know that this one is theirs and was refused by mistake. Whoever is refused here stays refused with a new code from this computer too. If you aren't sure, have somebody else who lets people in make them a code.")
    expect(says(w)).toContain('Once their Radio has heard the refusal it asks no more: tell them to join again with the same code and the same name.')
    expect(says(w)).not.toContain('Ask again now')
    expect(says(w)).toContain('A refusal holds for one key. Somebody can ask again with another, under any name, while a code still works. Cancel the code under Invite code to stop that.')
  })

  it('says that letting somebody in stops Work together, where that is on', async () => {
    const stops = 'everyone in studio has them in the network. Work together stops there until everyone turns it on again. They hear it'
    const w = await screen(waits([asking(lee, 'Lee Park')])); await press(w, 'Let in')
    expect(says(w)).not.toContain(stops)
    const fake = radio({}, [network(studio, 'studio', { work_together: true })]); fake.state.asking = [asking(lee, 'Lee Park')]
    const on = await screen(fake); await press(on, 'Let in')
    expect(says(on)).toContain(stops)
  })

  it('counts as let in when Radio still tells the others and who waits can’t be read again', async () => {
    const answers: Row[] = [{ ok: true, computers: [asking(lee, 'Lee Park')] }]
    const w = await screen(radio({ network_computer_list: () => answers.shift() ?? refuse('the network store is busy'), network_computer_accept: refuse('still telling the other computers; check network_computer_list later') }))
    await press(w, 'Let in'); await press(w, 'Let “Lee Park” in')
    expect(w.find('.invalid-feedback').exists()).toBe(false)
  })

  it('counts as in while Radio still tells the others', async () => {
    const fake = waits([asking(lee, 'Lee Park')], { network_computer_accept: () => { fake.state.asking = []; return refuse('still telling the other computers; check network_computer_list later') } })
    const w = await screen(fake)
    await press(w, 'Let in'); await press(w, 'Let “Lee Park” in')
    expect(w.find('.invalid-feedback').exists()).toBe(false)
    expect(w.find('.asking').exists()).toBe(false)
  })

  it('is refused at once, and can be let in after all', async () => {
    const fake = waits([asking(lee, 'Lee Park')])
    const w = await screen(fake)
    await press(w, 'Refuse')
    expect(sent(fake, 'network_computer_block')).toEqual([{ network: studio, computer: lee }])
    expect(w.find('.asking').exists()).toBe(false)
    await press(w, 'Show the one refused here')
    expect(w.get('.asking').text()).toContain('Refused here')
    expect(buttons(w)).not.toContain('Refuse')
    await press(w, 'Let in after all'); await press(w, 'Let “Lee Park” in')
    expect(sent(fake, 'network_computer_accept')).toEqual([{ network: studio, computer: lee }])
  })

  it('shows here within seconds, and the network’s other computers never as one who waits', async () => {
    const fake = waits([{ ...asking(wren), state: 'accepted', participant: undefined }, { ...asking(maple), state: 'removed', participant: undefined }])
    const w = await screen(fake)
    expect(w.find('.asking').exists()).toBe(false)
    fake.state.asking.push(asking(lee, 'Lee Park'), asking(twin, 'lee park'))
    await wait(10_000)
    expect(w.findAll('.asking')).toHaveLength(2)
    const reads = sent(fake, 'network_computer_list').length
    w.unmount(); mounted.pop()
    await wait(60_000)
    expect(sent(fake, 'network_computer_list')).toHaveLength(reads)
  })

  it('keeps an open question while the list is read again', async () => {
    const w = await screen(waits([asking(lee, 'Lee Park')]))
    await press(w, 'Let in')
    await wait(30_000)
    expect(buttons(w)).toContain('Let “Lee Park” in')
  })

  it.each([
    ['too many admissions this hour', 'This computer has let in as many as it may this hour. Try again later.'],
    ['that computer is not waiting to join here', "They don't wait here any more."],
    ['only the founder or an admitter lets a computer into a network', "This computer doesn't let people into \u2068studio\u2069 any more."],
  ])('says what %s means', async (refusal, meaning) => {
    const w = await screen(waits([asking(lee, 'Lee Park')], { network_computer_accept: refuse(refusal) }))
    await press(w, 'Let in'); await press(w, 'Let “Lee Park” in')
    expect(w.get('.invalid-feedback').text()).toBe(meaning)
  })

  it('starts the question again when they go by another name meanwhile', async () => {
    const fake = radio(); fake.state.asking = [asking(lee, 'Lee Park')]
    const w = await screen(fake)
    await press(w, 'Let in')
    fake.state.asking = [asking(lee, 'Robin Vale')]
    await wait(10_000)
    expect(says(w)).toContain('“Robin Vale”')
    expect(says(w)).not.toContain('Ask them first')
    expect(sent(fake, 'network_computer_accept')).toEqual([])
  })
  it('may have been let in when Radio didn’t answer', async () => {
    const w = await screen(waits([asking(lee, 'Lee Park')], { network_computer_accept: 'unreachable' }))
    await press(w, 'Let in'); await press(w, 'Let “Lee Park” in')
    expect(w.get('.invalid-feedback').text()).toContain('this may have been done or not')
  })

  it('says so when who waits can’t be read, and keeps who it knew of', async () => {
    let broken = false
    const fake = waits([asking(lee, 'Lee Park')], { network_computer_list: () => broken ? refuse('the network store is busy') : { ok: true, computers: fake.state.asking } })
    const w = await screen(fake)
    broken = true
    await wait(10_000)
    expect(says(w)).toContain("Who waits to be let in can't be shown: the network store is busy")
    expect(w.findAll('.asking')).toHaveLength(1)
  })
})

describe('vouching for a name', () => {
  it('takes a second click and the very name that was shown', async () => {
    const fake = radio()
    const w = await screen(fake)
    await press(w, 'Vouch')
    expect(sent(fake, 'network_vouch')).toEqual([])
    expect(says(w)).toContain('How you appear')
    await press(w, 'Vouch for “Wren”')
    expect(sent(fake, 'network_vouch')).toEqual([{ network: studio, computer: wren, name: 'Wren' }])
    expect(says(w)).toContain('vouched for')
    expect(buttons(w)).not.toContain('Vouch')
  })

  it('is taken back at once, and only what this computer vouched for', async () => {
    const fake = radio()
    fake.state.people = [person(mine, 'Jordan'), person(wren, 'Wren', { vouched_by: mine }), person(maple, 'Maple', { vouched_by: lee })]
    const w = await screen(fake)
    expect(buttons(w).filter(text => text === 'Take back')).toHaveLength(1)
    expect(buttons(w)).not.toContain('Vouch')
    await press(w, 'Take back')
    expect(sent(fake, 'network_vouch_remove')).toEqual([{ network: studio, computer: wren }])
    expect(buttons(w)).toContain('Vouch')
  })

  it('isn’t offered for oneself or for a computer without a name', async () => {
    const fake = radio()
    fake.state.people = [person(mine, 'Jordan'), person(wren)]
    expect(buttons(await screen(fake))).not.toContain('Vouch')
  })

  it('signs nothing when they changed their name meanwhile', async () => {
    const w = await screen(radio({ network_vouch: refuse('that computer shows another name') }))
    await press(w, 'Vouch'); await press(w, 'Vouch for “Wren”')
    expect(w.get('.invalid-feedback').text()).toBe('They changed their name meanwhile, so nothing was signed. Look at the new one first.')
  })
})
