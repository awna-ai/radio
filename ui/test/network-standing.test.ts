import { readFileSync } from 'node:fs'
import { join } from 'node:path'
import { flushPromises, mount } from '@vue/test-utils'
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import RadioScreen from '../src/RadioScreen.vue'
import { standingWords } from '../src/standing'
import { RadioError, radioTransport } from '../src/transport'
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
    const note = page(w).get('[role=status]').text()
    expect(note).toContain('It counts as external either way')
    expect(note).toContain("Radio asked you about this in its own alert. This screen can't see what you chose there, so close this once you have answered.")
    expect(note).not.toContain('two minutes')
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

  it('says that nothing changes without a yes when Radio didn’t answer', async () => {
    const w = await screen(radio({ network_scope_set: 'unreachable' }), 'studio')
    await press(w, 'External')
    expect(plain(page(w).get('.invalid-feedback').text())).toBe("Radio didn't answer. Nothing changes unless you say so in its own alert, should that still show.")
  })
})

describe('direct connections', () => {
  it('asks for no port that another network waits for a yes on', async () => {
    const fake = radio({}, [network(studio, 'studio', 'internal'), network(library, 'library', 'internal')])
    const w = await screen(fake, 'studio')
    await press(w, 'Allow direct connections')
    await pick(w, 'library')
    await press(w, 'Allow direct connections')
    expect(sent(fake, 'network_direct_set')).toEqual([{ network: studio, port: 7342 }, { network: library, port: 7343 }])
    await press(w, 'Allow direct connections')
    expect(sent(fake, 'network_direct_set')[2]).toEqual({ network: library, port: 7343 })
    await page(w).get('[role=status] .btn-close').trigger('click')
    await pick(w, 'studio')
    fake.change(studio, { direct_port: 7342 })
    await tick()
    await press(w, 'Use the relay only')
    fake.change(studio, { direct_port: undefined })
    await tick()
    await pick(w, 'library')
    await press(w, 'Allow direct connections')
    expect(sent(fake, 'network_direct_set').at(-1)).toEqual({ network: library, port: 7342 })
  })

  it('counts the port of an ask that Radio hasn’t taken yet, and not of one it refused', async () => {
    const answers: ((value: Record<string, unknown>) => void)[] = []
    const fake = radio({ network_direct_set: () => new Promise<Record<string, unknown>>(resolve => { answers.push(resolve) }) }, [network(studio, 'studio', 'internal'), network(library, 'library', 'internal')])
    const w = await screen(fake, 'studio')
    await press(w, 'Allow direct connections')
    await pick(w, 'library')
    await press(w, 'Allow direct connections')
    expect(sent(fake, 'network_direct_set').map(request => request?.port)).toEqual([7342, 7343])
    answers[0]!(refuse('too many steps wait for confirmation')); answers[1]!(refuse('too many steps wait for confirmation')); await flushPromises()
    await press(w, 'Allow direct connections')
    expect(sent(fake, 'network_direct_set').at(-1)?.port).toBe(7342)
  })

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

  it.each(['Turn on here', 'Turn off here'])('says that it can’t see the answer to %s while not everyone’s is on', async text => {
    const w = await screen(radio(), 'studio')
    await press(w, text)
    await tick(30)
    expect(page(w).get('[role=status]').text()).toContain("This screen can't see what you chose there, so close this once you have answered.")
    await page(w).get('[role=status] .btn-close').trigger('click')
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

  it('reads the name again when Radio didn’t say whether it changed it', async () => {
    const fake = radio({ network_name_set: request => { fake.state.name = String(request?.name); return 'unreachable' } })
    const w = await screen(fake, 'studio')
    await press(w, 'Change name')
    await page(w).get('input').setValue('Jo')
    await page(w).get('form').trigger('submit'); await flushPromises()
    expect(plain(page(w).get('.invalid-feedback').text())).toBe("Radio didn't answer, so this may have been done or not. See which before you try again.")
    expect(says(w)).toContain('“Jo”')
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
    await press(w, 'Delete studio here')
    expect(button(w, 'Delete it all').attributes('disabled')).toBeUndefined()
    expect(says(w)).not.toContain('It stays marked external')
  })

  it('says why Radio didn’t leave', async () => {
    const w = await screen(radio({ network_leave: refuse('a relay change for this network is still running') }), 'studio')
    await press(w, 'Leave studio')
    await press(w, 'Leave it')
    expect(plain(page(w).get('.invalid-feedback').text())).toBe("Radio is still telling this network's relay about a change. Try again in a moment.")
    expect(button(w, 'Leave it').attributes('disabled')).toBeUndefined()
  })

  it('claims nothing about a leave that Radio didn’t answer: it may have happened', async () => {
    const w = await screen(radio({ network_leave: 'unreachable' }), 'studio')
    await press(w, 'Leave studio')
    await press(w, 'Leave it')
    expect(plain(page(w).get('.invalid-feedback').text())).toBe("Radio didn't answer, so this may have been done or not. See which before you try again.")
  })

  it('reads the list once more when it was asked to while it was being read', async () => {
    const lists: ((value: Record<string, unknown>) => void)[] = []
    const rows = [network(studio, 'studio', 'internal')]
    let held = false
    const fake = radio({ network_leave: { ok: true, delivered: 0 }, network_list: () => held ? new Promise<Record<string, unknown>>(resolve => { lists.push(resolve) }) : { ok: true, shared: false, networks: rows } }, rows)
    const w = await screen(fake, 'studio')
    await press(w, 'Leave studio')
    held = true
    await tick()
    expect(lists).toHaveLength(1)
    await press(w, 'Leave it')
    expect(lists).toHaveLength(1)
    lists[0]!({ ok: true, shared: false, networks: rows }); await flushPromises()
    await vi.advanceTimersByTimeAsync(0)
    expect(lists).toHaveLength(2)
    lists[1]!({ ok: true, shared: false, networks: [{ ...rows[0], state: 'left' }] }); await flushPromises()
    expect(buttons(w)).toContain('Delete studio here')
  })

  it('takes no second leave while the list still shows the network', async () => {
    const fake = radio({ network_leave: { ok: true, delivered: 0 } })
    const w = await screen(fake, 'studio')
    await press(w, 'Leave studio')
    await press(w, 'Leave it')
    expect(button(w, 'Leave it').attributes('disabled')).toBeDefined()
    await press(w, 'Leave it')
    expect(sent(fake, 'network_leave')).toHaveLength(1)
  })

  it('says so when Radio stopped part-way through a delete, after the network went from its list', async () => {
    const fake = radio({ network_forget: () => { fake.state.rows = fake.state.rows.filter(row => row.id !== makers); return refuse('the network folder is not usable') } }, [network(home, 'home', 'personal'), network(makers, 'makers', 'external', { state: 'left' })])
    const w = await screen(fake, 'makers')
    await press(w, 'Delete makers here')
    await press(w, 'Delete it all')
    expect(w.find('.network-page').exists()).toBe(false)
    expect(says(w)).toContain("Radio deleted the rooms of makers, but couldn't delete all of its files, so its keys may still be on this computer.")
    await tick(2)
    expect(says(w)).toContain("couldn't delete all of its files")
    await w.get('[aria-label="Close"]').trigger('click')
    expect(says(w)).not.toContain("couldn't delete all of its files")
  })

  /** A left makers whose delete Radio answers by hand, after it took the network from its list. */
  function slowDelete() {
    let answer!: (value: Record<string, unknown>) => void
    const fake = radio({ network_forget: () => new Promise<Record<string, unknown>>(resolve => { answer = value => { fake.state.rows = fake.state.rows.filter(row => row.id !== makers); resolve(value) } }) },
      [network(home, 'home', 'personal'), network(studio, 'studio', 'internal'), network(library, 'library', 'internal', { state: 'left' }), network(makers, 'makers', 'external', { state: 'left' })])
    return { fake, answer: async (value: Record<string, unknown>) => { answer(value); await flushPromises() } }
  }
  const files = "couldn't delete all of its files"

  it('says so also when the person looks at another network by then, until they close it or a delete is whole', async () => {
    const { fake, answer } = slowDelete()
    const w = await screen(fake, 'makers')
    await press(w, 'Delete makers here')
    await press(w, 'Delete it all')
    await pick(w, 'studio')
    await answer(refuse('the network folder is not usable'))
    expect(says(w)).toContain(`Radio deleted the rooms of makers, but ${files}`)
    await press(w, 'Leave studio')
    await press(w, 'Leave it')
    expect(says(w)).toContain(files)
    await pick(w, 'library')
    await press(w, 'Delete library here')
    await press(w, 'Delete it all')
    await answer({ ok: true })
    expect(says(w)).not.toContain(files)
  })

  it('claims nothing of files when it is a leave that Radio refuses', async () => {
    const fake = radio({ network_leave: () => { fake.state.rows = fake.state.rows.filter(row => row.id !== studio); return refuse('the network folder is not usable') } })
    const w = await screen(fake, 'studio')
    await press(w, 'Leave studio')
    await press(w, 'Leave it')
    expect(w.find('.network-page').exists()).toBe(false)
    expect(says(w)).not.toContain(files)
  })

  it('claims nothing of a leave that ended without an answer once the list shows it', async () => {
    let fail!: () => void
    const fake = radio({ network_leave: () => new Promise((_, reject) => { fail = () => reject(new Error('timeout')) }) })
    const w = await screen(fake, 'studio')
    await press(w, 'Leave studio')
    await press(w, 'Leave it')
    fake.change(studio, { state: 'left' })
    await tick()
    fail(); await flushPromises()
    expect(buttons(w)).toContain('Delete studio here')
    expect(page(w).find('.invalid-feedback').exists()).toBe(false)
  })

  it('takes the keyboard from nobody who types elsewhere by then', async () => {
    const elsewhere = document.body.appendChild(document.createElement('input'))
    let answer!: () => void
    const fake = radio({ network_name_set: () => new Promise<Record<string, unknown>>(resolve => { answer = () => resolve({ ok: true, network_participant: own('Jo') }) }) })
    const w = mount(RadioScreen, { props: { words, tab: 'networks' }, attachTo: document.body, global: { provide: { [radioTransport.key as symbol]: fake } } })
    mounted.push(w); await flushPromises()
    await pick(w, 'studio')
    await press(w, 'Leave studio')
    elsewhere.focus()
    fake.change(studio, { state: 'removed' })
    await tick()
    expect(document.activeElement).toBe(elsewhere)
    fake.change(studio, { state: 'member' })
    await tick()
    await press(w, 'Change name')
    await page(w).get('input').setValue('Jo')
    await page(w).get('form').trigger('submit')
    elsewhere.focus()
    answer(); await flushPromises()
    expect(page(w).find('form').exists()).toBe(false)
    expect(document.activeElement).toBe(elsewhere)
    elsewhere.remove()
  })

  it('claims no deleted rooms while the network is still in Radio’s list', async () => {
    const w = await screen(radio({ network_forget: refuse('the network folder is not usable') }, [network(makers, 'makers', 'external', { state: 'left' })]), 'makers')
    await press(w, 'Delete makers here')
    await press(w, 'Delete it all')
    expect(plain(page(w).get('.invalid-feedback').text())).toBe('Radio refused it: the network folder is not usable')
    expect(says(w)).not.toContain("couldn't delete all of its files")
  })

  it.each(['no such network', 'unreachable'])('claims no kept keys when a delete ends with %s and the network is gone', async answer => {
    const fake = radio({ network_forget: () => { fake.state.rows = fake.state.rows.filter(row => row.id !== makers); if (answer === 'unreachable') throw new Error('closed'); return refuse(answer) } }, [network(home, 'home', 'personal'), network(makers, 'makers', 'external', { state: 'left' })])
    const w = await screen(fake, 'makers')
    await press(w, 'Delete makers here')
    await press(w, 'Delete it all')
    expect(w.find('.network-page').exists()).toBe(false)
    expect(says(w)).not.toContain("couldn't delete all of its files")
  })

  it('shows which one it is when another network has the same name', async () => {
    const w = await screen(radio({}, [network(studio, 'studio', 'internal'), network(makers, 'studio', 'external', { state: 'left' })]))
    await pick(w, 'cccccccc')
    await press(w, 'Delete studio (cccccccc) here')
    expect(says(w)).toContain(`Another network has this name too. This one: External, with the id ${makers}`)
    await pick(w, 'bbbbbbbb')
    await press(w, 'Leave studio (bbbbbbbb)')
    expect(says(w)).toContain(`This one: Internal, with the id ${studio}`)
    const other = await screen(radio(), 'studio')
    await press(other, 'Leave studio')
    expect(says(other)).not.toContain('Another network has this name')
  })

  it('moves the keyboard to the way back, and home again', async () => {
    const w = mount(RadioScreen, { props: { words, tab: 'networks' }, attachTo: document.body, global: { provide: { [radioTransport.key as symbol]: radio() } } })
    mounted.push(w); await flushPromises()
    await pick(w, 'studio')
    await press(w, 'Leave studio')
    expect(document.activeElement?.textContent).toBe('Stay')
    await press(w, 'Stay')
    expect(document.activeElement?.textContent).toContain('Leave studio')
    await press(w, 'Change name')
    expect(document.activeElement?.tagName).toBe('INPUT')
    await press(w, 'Cancel')
    expect(document.activeElement?.textContent).toBe('Change name')
    await press(w, 'Change name')
    await page(w).get('input').setValue('Jo')
    await page(w).get('form').trigger('submit'); await flushPromises()
    expect(document.activeElement?.textContent).toBe('Change name')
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
    expect(says(w)).toContain('To join it again, delete it first.')
    await press(w, 'Delete makers here')
    expect(sent(fake, 'network_forget')).toEqual([])
    for (const said of ["can't be brought back", 'drafts that wait for your review', 'recovery key', 'It stays marked external']) expect(says(w)).toContain(said)
    await press(w, 'Delete it all')
    expect(says(w)).not.toContain("couldn't delete all of its files")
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
    expect(card(w).findAll('button').map(item => item.attributes('aria-label'))).toEqual(['Delete what is kept of network dddddddd…', 'Delete what is kept of network cccccccc…'])
    expect(card(w).text()).not.toContain('are listed')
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
    await tick(11)
    expect(sent(fake, 'network_left_list')).toHaveLength(2)
  })

  it('reads it again when a network is left, and stops with the view', async () => {
    const { fake, w } = await gone()
    fake.state.rows = [network(home, 'home', 'personal', { state: 'left' })]
    await tick()
    expect(sent(fake, 'network_left_list')).toHaveLength(2)
    w.unmount()
    await tick(24)
    expect(sent(fake, 'network_left_list')).toHaveLength(2)
  })

  it('says when there may be more than it lists', async () => {
    const { w } = await gone({ network_left_list: { ok: true, left_networks: Array.from({ length: 100 }, (_, i) => ({ network: i.toString(16).padStart(64, '0'), rooms: 1 })) } })
    expect(card(w).text()).toContain('Only the first 100 are listed.')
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
    expect((await gone({ network_left_list: 'unreachable' })).w.find('.kept-networks').exists()).toBe(false)
    const other = await gone({ network_left_delete: refuse('leave the network first') })
    await card(other.w).get('button').trigger('click'); await flushPromises()
    expect(card(other.w).get('.invalid-feedback').text()).toBe('This computer is in that network again, so nothing was deleted.')
  })
})

it('changes no mark of a network whose kind this screen doesn’t know', async () => {
  const w = await screen(radio({}, [network(studio, 'studio', 'guild')]), 'studio')
  for (const text of ['Internal', 'External', 'Allow direct connections', 'Turn on here', 'Turn off here']) expect(buttons(w)).not.toContain(text)
})

const refusals = {
  'that change already waits for confirmation': 'Radio is asking you about this already, maybe for another choice. Answer its own alert first.',
  "this computer cannot show Radio's confirmation": "Radio can't ask you on this computer, so this changes only with the radio command, while Radio is stopped.",
  "a shared computer's marks change only at its own command line": 'This is a shared computer, so this changes only at its own command line.',
  'a shared computer deletes that only at its own command line': 'This is a shared computer, which deletes that only at its own command line.',
  'that network was left': "This computer isn't in studio any more.",
  'this computer was removed from that network': "This computer isn't in studio any more.",
  'no such network': "This computer isn't in studio any more.",
  'this computer has no link address': 'This computer has no link address yet, which a direct connection needs. Give it one first: run radio link address add with its address in a terminal.',
  'another network holds that port': 'Another network of this computer took that port meanwhile. Try again.',
  'not a display name': "Radio doesn't take this name. It can't hold hidden characters.",
  'a relay change for this network is still running': "Radio is still telling this network's relay about a change. Try again in a moment.",
  'leave the network first': 'This computer is in that network again, so nothing was deleted.',
}
it.each(Object.entries(refusals))('says “%s” in plain words', (message, said) => { expect(standingWords(new RadioError('network_scope_set', 'refused', message), 'studio')).toBe(said) })
it('knows each of these refusals by the words Radio has for it', () => {
  const daemon = ['radio/src/server.rs', 'radio/src/server/marks.rs', 'radio/src/server/relay_ops.rs', 'radio/src/deliberation.rs', 'radio-link/src/fleet_db.rs', 'radio-link/src/endpoint.rs', 'radio-link/src/participant.rs', 'radio-rooms/src/store.rs']
    .map(file => readFileSync(join(process.cwd(), '../crates', file), 'utf8')).join('\n')
  for (const message of Object.keys(refusals)) expect(daemon, message).toContain(`"${message}"`)
  expect(daemon).toContain('const FOLDER: &str = "the network folder is not usable"')
})

it('changes no mark on a shared computer, but its name there and leaving', async () => {
  const w = await screen(radio({}, undefined, true), 'studio')
  expect(buttons(w)).toEqual(expect.arrayContaining(['Change name', 'Leave studio']))
  for (const text of ['Internal', 'External', 'Allow direct connections', 'Turn on here', 'Turn off here']) expect(buttons(w)).not.toContain(text)
  expect(says(w)).toContain('only its own command line changes that')
})
