import { flushPromises, mount } from '@vue/test-utils'
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import RadioScreen from '../src/RadioScreen.vue'
import { radioTransport } from '../src/transport'
import { fixtureTransport } from './fake-transport'

const words = { deliberations: 'Panels', deliberation: 'Panel', thisComputer: 'this computer', person: 'sam' }
const id = (letter: string) => letter.repeat(64)
const [home, studio, makers, library] = ['a', 'b', 'c', 'd'].map(id) as [string, string, string, string]
type Row = Record<string, unknown> & { id: string }
const network = (at: string, name: string, scope: string, extra = {}): Row => ({ id: at, name, scope, state: 'member', work_together: false, ...extra })
const own = (name: string | undefined, extra = {}) => ({ computer: id('2'), own: true, participant: { fingerprint: '2'.repeat(16), ...(name === undefined ? {} : { name }), ...extra } })
const mounted: ReturnType<typeof mount>[] = []
beforeEach(() => { localStorage.clear(); vi.useFakeTimers() })
afterEach(() => { mounted.splice(0).forEach(w => w.unmount()); vi.useRealTimers() })

type Overrides = Parameters<typeof fixtureTransport>[0]
/** A Radio whose networks a test changes by hand, as the person's yes in Radio's own alert would. */
function radio(overrides: Overrides = {}, rows: Row[] = [network(home, 'home', 'personal'), network(studio, 'studio', 'internal'), network(makers, 'makers', 'external')], shared = false) {
  const state = { rows, name: 'Jordan' as string | undefined, left: [] as unknown[] }
  const asking = { ok: true, confirming: true }
  const fake = fixtureTransport({
    network_list: () => ({ ok: true, shared, networks: state.rows }),
    computer_list: { ok: true, computers: [] },
    network_participant_list: () => ({ ok: true, network_participants: [own(state.name)] }),
    network_link_list: { ok: true, network_links: [], network_link_asks: [] },
    network_left_list: () => ({ ok: true, left_networks: state.left }),
    network_scope_set: asking, network_direct_set: asking, network_work_together_set: asking, network_left_delete: asking,
    network_name_set: request => { state.name = String(request?.name).trim(); return { ok: true, network_participant: own(state.name) } },
    ...overrides,
  })
  const change = (at: string, extra: Record<string, unknown>) => { state.rows = state.rows.map(row => row.id === at ? { ...row, ...extra } : row) }
  return { ...fake, state, change }
}
type Fake = ReturnType<typeof radio>
async function screen(fake: Fake, name?: string) {
  const w = mount(RadioScreen, { props: { words, tab: 'networks' }, global: { provide: { [radioTransport.key as symbol]: fake } } })
  mounted.push(w); await flushPromises()
  if (name) await pick(w, name)
  return w
}
type Screen = Awaited<ReturnType<typeof screen>>
async function pick(w: Screen, name: string) { await w.findAll('.network-list .list-group-item').find(item => item.text().includes(name))!.trigger('click'); await flushPromises() }
const page = (w: Screen) => w.get('.network-page')
const buttons = (w: Screen) => w.findAll('button').map(item => item.text())
const button = (w: Screen, text: string) => w.findAll('button').find(item => item.text() === text)!
async function press(w: Screen, text: string) { await button(w, text).trigger('click'); await flushPromises() }
async function tick(times = 1) { for (let i = 0; i < times; i++) { await vi.advanceTimersByTimeAsync(5000); await flushPromises() } }
const sent = (fake: Fake, op: string) => fake.calls.filter(call => call.op === op).map(call => call.request)
/** Without the marks that keep a name apart from the words around it. */
const plain = (text: string) => text.replace(/[\u2068\u2069]/g, '').replace(/\s+/g, ' ').trim()
const says = (w: Screen) => plain(w.text())
const refuse = (error: string) => ({ ok: false, error })

describe('how the person treats a network', () => {
  it('asks Radio, says so until the change shows, and changes nothing by itself', async () => {
    const fake = radio()
    const w = await screen(fake, 'studio')
    expect(button(w, 'Internal').attributes('aria-pressed')).toBe('true')
    expect(button(w, 'External').attributes('aria-pressed')).toBe('false')
    expect(says(w)).toContain("Marking it external also turns off direct connections and this computer's Work together there.")
    await press(w, 'External')
    expect(sent(fake, 'network_scope_set')).toEqual([{ network: studio, scope: 'external' }])
    expect(page(w).get('[role=status]').text()).toContain('Radio asks you about this in its own alert')
    expect(page(w).get('[role=status]').text()).toContain('It stays Internal until you choose Change there.')
    await tick(3)
    expect(button(w, 'Internal').attributes('aria-pressed')).toBe('true')
    expect(page(w).find('[role=status]').exists()).toBe(true)
    fake.change(studio, { scope: 'external' })
    await tick()
    expect(button(w, 'External').attributes('aria-pressed')).toBe('true')
    expect(page(w).find('[role=status]').exists()).toBe(false)
  })

  it('keeps what was asked while the person looks at another network, and never shows it there', async () => {
    const w = await screen(radio(), 'studio')
    await press(w, 'External')
    await pick(w, 'makers')
    expect(page(w).find('[role=status]').exists()).toBe(false)
    await pick(w, 'studio')
    expect(page(w).get('[role=status]').text()).toContain('It stays Internal')
  })

  it('can be asked to keep a network external, which no row of Radio’s shows', async () => {
    const fake = radio()
    const w = await screen(fake, 'makers')
    expect(says(w)).toContain('Its links count only once you have said which it is, so choose External to keep it so.')
    await press(w, 'External')
    expect(sent(fake, 'network_scope_set')).toEqual([{ network: makers, scope: 'external' }])
    await tick(2)
    expect(page(w).get('[role=status]').text()).toContain('It counts as external either way')
    await page(w).get('[role=status] .btn-close').trigger('click')
    expect(page(w).find('[role=status]').exists()).toBe(false)
  })

  it('asks nothing about the mark a private network has already', async () => {
    const fake = radio()
    const w = await screen(fake, 'studio')
    await press(w, 'Internal')
    expect(sent(fake, 'network_scope_set')).toEqual([])
  })

  it('takes no second press while Radio is being asked', async () => {
    let answer!: (value: Record<string, unknown>) => void
    const fake = radio({ network_scope_set: () => new Promise<Record<string, unknown>>(resolve => { answer = resolve }) })
    const w = await screen(fake, 'studio')
    await press(w, 'External')
    expect(button(w, 'External').attributes('disabled')).toBeDefined()
    await press(w, 'External')
    expect(sent(fake, 'network_scope_set')).toHaveLength(1)
    answer({ ok: true, confirming: true }); await flushPromises()
    expect(button(w, 'External').attributes('disabled')).toBeUndefined()
  })

  it('asks once for two clicks that come before the button can close', async () => {
    const fake = radio()
    const w = await screen(fake, 'studio')
    const external = button(w, 'External').element as HTMLButtonElement
    external.click(); external.click(); await flushPromises()
    expect(sent(fake, 'network_scope_set')).toHaveLength(1)
  })

  it('forgets what was asked once this computer is out of the network, also when it joins again', async () => {
    const fake = radio()
    const w = await screen(fake, 'studio')
    await press(w, 'External')
    fake.change(studio, { state: 'left' })
    await tick()
    fake.change(studio, { state: 'member' })
    await tick()
    expect(button(w, 'External').attributes('aria-pressed')).toBe('false')
    expect(page(w).find('[role=status]').exists()).toBe(false)
  })

  it('keeps a network’s name apart from the words of a refusal', async () => {
    const w = await screen(radio({ network_scope_set: refuse('that network was left') }), 'studio')
    await press(w, 'External')
    expect(page(w).get('.invalid-feedback').text()).toBe("This computer isn't in \u2068studio\u2069 any more.")
  })

  it.each([
    ['that change already waits for confirmation', 'Radio is asking you about this already, maybe for another choice. Answer its own alert first.'],
    ['too many steps wait for confirmation', 'Radio has several questions waiting for you already. Answer those first.'],
    ["this computer cannot show Radio's confirmation", "Radio can't ask you on this computer, so this changes only with the radio command, while Radio is stopped."],
    ['this computer was removed from that network', "This computer isn't in studio any more."],
    ['not allowed', 'Radio refused it: not allowed'],
  ])('says what a refusal means: %s', async (error, said) => {
    const w = await screen(radio({ network_scope_set: refuse(error) }), 'studio')
    await press(w, 'External')
    expect(plain(page(w).get('.invalid-feedback').text())).toBe(said)
    expect(page(w).find('[role=status]').exists()).toBe(false)
  })

  it('takes an answer that doesn’t say it asked for no answer: an older Radio changes the mark at once', async () => {
    const w = await screen(radio({ network_scope_set: { ok: true } }), 'studio')
    await press(w, 'External')
    expect(plain(page(w).get('.invalid-feedback').text())).toBe("Radio's answer couldn't be read. See whether anything changed before you try again.")
    expect(page(w).find('[role=status]').exists()).toBe(false)
  })

  it('says that nothing was asked when Radio can’t be reached', async () => {
    const w = await screen(radio({ network_scope_set: 'unreachable' }), 'studio')
    await press(w, 'External')
    expect(plain(page(w).get('.invalid-feedback').text())).toBe("Radio isn't reachable, so nothing was asked or changed.")
  })
})

describe('direct connections', () => {
  it('asks for a port no other network has, and says so until Radio shows it', async () => {
    const fake = radio({}, [network(studio, 'studio', 'internal'), network(library, 'library', 'internal', { direct_port: 7342 }), network(makers, 'makers', 'internal', { direct_port: 7343 })])
    const w = await screen(fake, 'studio')
    await press(w, 'Allow direct connections')
    expect(sent(fake, 'network_direct_set')).toEqual([{ network: studio, port: 7344 }])
    expect(page(w).get('[role=status]').text()).toContain('It stays relay only until you choose Change there.')
    fake.change(studio, { direct_port: 7344 })
    await tick()
    expect(page(w).find('[role=status]').exists()).toBe(false)
    expect(says(w)).toContain('Direct allowed, on port 7344')
    await press(w, 'Use the relay only')
    expect(sent(fake, 'network_direct_set')[1]).toEqual({ network: studio, port: null })
    expect(page(w).get('[role=status]').text()).toContain('It stays direct until you choose Change there.')
    fake.change(studio, { direct_port: undefined })
    await tick()
    expect(page(w).find('[role=status]').exists()).toBe(false)
  })

  it('offers none for an external network, which is never direct', async () => {
    const w = await screen(radio(), 'makers')
    expect(buttons(w)).not.toContain('Allow direct connections')
    expect(says(w)).toContain('An external network is never direct.')
  })

  it('says what this computer lacks for one', async () => {
    const w = await screen(radio({ network_direct_set: refuse('this computer has no link address') }), 'studio')
    await press(w, 'Allow direct connections')
    expect(plain(page(w).get('.invalid-feedback').text())).toContain('This computer has no link address yet')
  })

  it('says so when another network took the port meanwhile', async () => {
    const w = await screen(radio({ network_direct_set: refuse('another network holds that port') }), 'studio')
    await press(w, 'Allow direct connections')
    expect(plain(page(w).get('.invalid-feedback').text())).toBe('Another network of this computer took that port meanwhile. Try again.')
  })
})

describe('Work together', () => {
  it('asks for this computer’s own part, and says what the screen can’t know', async () => {
    const fake = radio()
    const w = await screen(fake, 'studio')
    expect(says(w)).toContain("Radio says here only when everyone's is on, not whether this computer's is.")
    await press(w, 'Turn on here')
    await press(w, 'Turn off here')
    expect(sent(fake, 'network_work_together_set')).toEqual([{ network: studio, on: true }, { network: studio, on: false }])
    await tick(2)
    expect(page(w).get('[role=status]').text()).toContain("This computer's stays as it is until you choose Change there.")
  })

  it('stops saying so once everyone’s is on, and then offers only to turn it off', async () => {
    const fake = radio()
    const w = await screen(fake, 'studio')
    await press(w, 'Turn on here')
    fake.change(studio, { work_together: true })
    await tick()
    expect(page(w).find('[role=status]').exists()).toBe(false)
    expect(buttons(w)).not.toContain('Turn on here')
    await press(w, 'Turn off here')
    expect(sent(fake, 'network_work_together_set')[1]).toEqual({ network: studio, on: false })
    fake.change(studio, { work_together: false })
    await tick()
    expect(page(w).find('[role=status]').exists()).toBe(false)
  })

  it('offers nothing in an external network, where it is never on', async () => {
    expect(buttons(await screen(radio(), 'makers'))).not.toContain('Turn on here')
  })
})

describe('this computer’s name in a network', () => {
  it('changes it, shows the name Radio answers, and reads the people again', async () => {
    const fake = radio()
    const w = await screen(fake, 'studio')
    const before = sent(fake, 'network_participant_list').length
    await press(w, 'Change name')
    const input = page(w).get('input')
    expect((input.element as HTMLInputElement).value).toBe('Jordan')
    await input.setValue('  Jo  ')
    await page(w).get('form').trigger('submit'); await flushPromises()
    expect(sent(fake, 'network_name_set')).toEqual([{ network: studio, name: '  Jo  ' }])
    expect(page(w).find('form').exists()).toBe(false)
    expect(says(w)).toContain('“Jo”')
    expect(says(w)).not.toContain('“Jordan”')
    expect(sent(fake, 'network_participant_list').length).toBeGreaterThan(before)
  })

  it('shows the new name also where the list can’t be read again', async () => {
    let fails = false
    const fake = radio({ network_participant_list: () => fails ? refuse('the network store is busy') : { ok: true, network_participants: [own('Jordan', { vouched_by: id('1') })] } })
    const w = await screen(fake, 'studio')
    fails = true
    await press(w, 'Change name')
    expect(says(w)).toContain("Whoever vouched for “Jordan” hasn't vouched for the new one.")
    await page(w).get('input').setValue('Jo')
    await page(w).get('form').trigger('submit'); await flushPromises()
    expect(says(w)).toContain('“Jo”')
    expect(says(w)).not.toContain('vouched for')
  })

  it('isn’t put back by a list that was asked for before the change', async () => {
    const waiting: ((value: Record<string, unknown>) => void)[] = []
    let slow = false
    const fake = radio({ network_participant_list: () => slow ? new Promise<Record<string, unknown>>(resolve => { waiting.push(resolve) }) : { ok: true, network_participants: [own(fake.state.name)] } })
    const w = await screen(fake, 'studio')
    slow = true
    await tick(12)
    expect(waiting).toHaveLength(1)
    await press(w, 'Change name')
    await page(w).get('input').setValue('Jo')
    await page(w).get('form').trigger('submit'); await flushPromises()
    slow = false
    waiting[0]!({ ok: true, network_participants: [own('Jordan')] }); await flushPromises()
    expect(says(w)).toContain('“Jo”')
  })

  it.each([[' '], ['é'.repeat(33)]])('sends no name Radio would refuse: %j', async name => {
    const fake = radio()
    const w = await screen(fake, 'studio')
    await press(w, 'Change name')
    await page(w).get('input').setValue(name)
    expect(button(w, 'Save').attributes('disabled')).toBeDefined()
    await page(w).get('form').trigger('submit'); await flushPromises()
    expect(sent(fake, 'network_name_set')).toEqual([])
  })

  it('keeps the form and says why when Radio refuses it, and Cancel closes it', async () => {
    const w = await screen(radio({ network_name_set: refuse('not a display name') }), 'studio')
    await press(w, 'Change name')
    await page(w).get('input').setValue('Jo')
    await page(w).get('form').trigger('submit'); await flushPromises()
    expect(plain(page(w).get('.invalid-feedback').text())).toBe("Radio doesn't take this name. It can't hold hidden characters.")
    await press(w, 'Cancel')
    expect(page(w).find('form').exists()).toBe(false)
    expect(says(w)).toContain('“Jordan”')
  })

  it('takes a name of 64 bytes, and none that is longer, empty or the one it has', async () => {
    const w = await screen(radio(), 'studio')
    await press(w, 'Change name')
    const closed = async (name: string) => { await page(w).get('input').setValue(name); return button(w, 'Save').attributes('disabled') !== undefined }
    expect(await closed('Jordan')).toBe(true)
    expect(await closed('é'.repeat(32))).toBe(false)
    expect(await closed('é'.repeat(32) + 'a')).toBe(true)
    expect(says(w)).toContain('That is too long for a name.')
    expect(await closed('  ')).toBe(true)
  })

  it('gives a computer with no name one', async () => {
    const fake = radio()
    fake.state.name = undefined
    const w = await screen(fake, 'studio')
    await press(w, 'Give it a name')
    expect((page(w).get('input').element as HTMLInputElement).value).toBe('')
  })
})

describe('leaving a network, and deleting what stays of it', () => {
  it('leaves only once the person says so twice, and shows it at once', async () => {
    const fake = radio({ network_leave: request => { fake.change(String(request?.network), { state: 'left' }); return { ok: true, delivered: 0 } } })
    const w = await screen(fake, 'studio')
    await press(w, 'Leave studio')
    expect(sent(fake, 'network_leave')).toEqual([])
    expect(says(w)).toContain('To come back you need a new code.')
    await press(w, 'Stay')
    expect(buttons(w)).toContain('Leave studio')
    await press(w, 'Leave studio')
    await press(w, 'Leave it')
    expect(sent(fake, 'network_leave')).toEqual([{ network: studio }])
    expect(says(w)).toContain('This computer left studio, so its rooms are read only here.')
    expect(buttons(w)).toContain('Delete studio here')
    expect(buttons(w)).not.toContain('Delete it all')
  })

  it('says why Radio didn’t leave', async () => {
    const w = await screen(radio({ network_leave: refuse('a relay change for this network is still running') }), 'studio')
    await press(w, 'Leave studio')
    await press(w, 'Leave it')
    expect(plain(page(w).get('.invalid-feedback').text())).toBe("Radio is still telling this network's relay about a change. Try again in a moment.")
    expect(buttons(w)).toContain('Leave it')
  })

  it('leaves a network this computer was removed from, which can’t be deleted before', async () => {
    const w = await screen(radio({}, [network(studio, 'studio', 'internal', { state: 'removed' })]), 'studio')
    expect(buttons(w)).toContain('Leave studio')
    expect(buttons(w)).not.toContain('Delete studio here')
    expect(buttons(w)).not.toContain('External')
    await press(w, 'Leave studio')
    expect(says(w)).toContain('To come back you need a new code.')
    expect(says(w)).not.toContain('stays in their lists')
    expect(says(w)).not.toContain('If you started')
  })

  it('deletes a left network once the person says so twice, naming what goes for good', async () => {
    const fake = radio({ network_forget: request => { fake.state.rows = fake.state.rows.filter(row => row.id !== request?.network); fake.state.left = [{ network: makers, rooms: 0, external: true }]; return { ok: true } } },
      [network(home, 'home', 'personal'), network(makers, 'makers', 'external', { state: 'left' })])
    const w = await screen(fake, 'makers')
    await press(w, 'Delete makers here')
    expect(sent(fake, 'network_forget')).toEqual([])
    for (const said of ["can't be brought back", 'recovery key', 'It stays marked external']) expect(says(w)).toContain(said)
    await press(w, 'Delete it all')
    expect(sent(fake, 'network_forget')).toEqual([{ network: makers }])
    expect(w.find('.network-page').exists()).toBe(false)
    expect(w.get('.network-list').text()).not.toContain('makers')
    expect(says(w)).toContain('Kept from networks that are gone')
  })

  it('offers neither for a state this screen doesn’t know, nor for a shared computer’s later personal network', async () => {
    const w = await screen(radio({}, [network(studio, 'studio', 'internal', { state: 'paused' }), network(library, 'grove', 'personal', { direct_port: 7402 })], true), 'studio')
    expect(buttons(w).filter(text => /^(Leave|Delete)/.test(text))).toEqual([])
    await pick(w, 'grove')
    expect(buttons(w).filter(text => /^(Leave|Delete)/.test(text))).toEqual([])
  })

  it('polls once each five seconds still, after it read the list out of turn', async () => {
    const fake = radio({ network_leave: { ok: true, delivered: 0 } })
    const w = await screen(fake, 'studio')
    await press(w, 'Leave studio')
    await press(w, 'Leave it')
    const before = sent(fake, 'network_list').length
    await tick(4)
    expect(sent(fake, 'network_list')).toHaveLength(before + 4)
  })
})

describe('what is kept of networks that are gone', () => {
  const kept = [{ network: library, rooms: 3, keys: true }, { network: makers, rooms: 0, external: true }]
  async function gone(overrides: Overrides = {}, shared = false) {
    const fake = radio(overrides, [network(home, 'home', 'personal')], shared)
    fake.state.left = kept
    return { fake, w: await screen(fake) }
  }
  const card = (w: Screen) => w.get('.kept-networks')

  it('lists it by id, and asks Radio to delete it, with nothing gone before a yes', async () => {
    const { fake, w } = await gone()
    const rows = card(w).findAll('.list-group-item').map(item => plain(item.text()))
    expect(rows[0]).toContain('Network dddddddd')
    expect(rows[0]).toContain('3 rooms')
    expect(rows[0]).toContain('A personal network of yours')
    expect(rows[1]).toContain('Marked external')
    await card(w).get('button').trigger('click'); await flushPromises()
    expect(sent(fake, 'network_left_delete')).toEqual([{ network: library }])
    expect(card(w).get('[role=status]').text()).toContain('Nothing is deleted until you choose Delete there.')
    fake.state.left = kept.slice(1)
    await tick()
    expect(card(w).findAll('.list-group-item')).toHaveLength(1)
    expect(card(w).find('[role=status]').exists()).toBe(false)
    const reads = sent(fake, 'network_left_list').length
    await tick(3)
    expect(sent(fake, 'network_left_list')).toHaveLength(reads)
  })

  it('asks once for two clicks that come before the button can close', async () => {
    const { fake, w } = await gone()
    const first = card(w).get('button').element as HTMLButtonElement
    first.click(); first.click(); await flushPromises()
    expect(sent(fake, 'network_left_delete')).toHaveLength(1)
  })

  it('shows what the newest read says, also when an older one answers after it', async () => {
    const answers: ((value: Record<string, unknown>) => void)[] = []
    const { fake, w } = await gone({ network_left_list: () => new Promise<Record<string, unknown>>(resolve => { answers.push(resolve) }) })
    fake.state.rows = [...fake.state.rows, network(studio, 'studio', 'internal')]
    await tick()
    expect(answers).toHaveLength(2)
    answers[1]!({ ok: true, left_networks: kept.slice(1) }); await flushPromises()
    answers[0]!({ ok: true, left_networks: kept }); await flushPromises()
    expect(card(w).findAll('.list-group-item')).toHaveLength(1)
  })

  it.each([[{ network: library, rooms: -1 }], [{ network: library }], [{ rooms: 1 }], [null]])('takes an entry it can’t read for no list: %j', async entry => {
    const { w } = await gone({ network_left_list: { ok: true, left_networks: [entry] } })
    expect(card(w).text()).toContain("can't be shown")
    expect(card(w).find('.list-group-item').exists()).toBe(false)
  })

  it('reads it once a minute while nothing was asked', async () => {
    const { fake } = await gone()
    await tick(11)
    expect(sent(fake, 'network_left_list')).toEqual([{ limit: 100 }])
    await tick()
    expect(sent(fake, 'network_left_list')).toHaveLength(2)
  })

  it('shows no card when there is nothing', async () => {
    expect((await screen(radio())).find('.kept-networks').exists()).toBe(false)
  })

  it('offers no button on a shared computer, which deletes that only at its own command line', async () => {
    const { w } = await gone({}, true)
    expect(card(w).find('button').exists()).toBe(false)
    expect(card(w).text()).toContain('only at its own command line')
  })

  it('says so when it can’t be read, and what a refusal means', async () => {
    const { w } = await gone({ network_left_list: refuse('not allowed') })
    expect(card(w).text()).toContain("can't be shown: not allowed")
    const other = await gone({ network_left_delete: refuse('leave the network first') })
    await card(other.w).get('button').trigger('click'); await flushPromises()
    expect(card(other.w).get('.invalid-feedback').text()).toBe('This computer is in that network again, so nothing was deleted.')
  })
})

it('changes no mark on a shared computer, but its name there and leaving', async () => {
  const w = await screen(radio({}, undefined, true), 'studio')
  expect(buttons(w)).toEqual(expect.arrayContaining(['Change name', 'Leave studio']))
  for (const text of ['Internal', 'External', 'Allow direct connections', 'Turn on here', 'Turn off here']) expect(buttons(w)).not.toContain(text)
  expect(says(w)).toContain('only its own command line changes that')
})
