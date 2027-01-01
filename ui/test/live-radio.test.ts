import { realpathSync } from 'node:fs'
import { join } from 'node:path'
import { mount } from '@vue/test-utils'
import { afterAll, beforeAll, beforeEach, afterEach, describe, expect, it, vi } from 'vitest'
import { RadioScreen, radioTransport, type RadioTransport } from '../src/index'
import { bringIn } from '../src/bringing'
import { askApprove, askDecline } from '../src/held'
import { takeStep } from '../src/linking'
import { askRelayMark } from '../src/relays'
import { postAsPerson } from '../src/rooms'
import { letIn, refuseToLetIn, takeBackVouch, vouchFor } from '../src/asking'
import { startNetwork } from '../src/starting'
import { askDeleteKept, askMark, standingWords, type Mark } from '../src/standing'
import { daemon, startRadio, type LiveRadio } from './live-radio'
import { refusal, screenOps } from './screen-ops'

it('refuses a strict run that has no daemon, instead of skipping the test below', async () => {
  vi.resetModules()
  vi.stubEnv('RADIO_UI_DAEMON', '')
  vi.stubEnv('RADIO_STRICT', '1')
  try { await expect(import('./live-radio')).rejects.toThrow('does not name a built radio') } finally { vi.unstubAllEnvs() }
})

// Every other test replays recorded answers. Here the screen talks to the daemon the gate just built, over
// its socket, as in an app: through a transport that forwards only the ops and fields the README lists.
describe.skipIf(!daemon)('the screen on a live Radio', { timeout: 60_000 }, () => {
  const words = { deliberations: 'Panels', deliberation: 'Panel', thisComputer: 'this computer', person: 'sam' }
  const juniper = { kind: 'helper', name: 'juniper' }
  /** The id of no network here. */
  const nowhere = '0'.repeat(64)
  let radio: LiveRadio
  let version: string
  let wrapper: ReturnType<typeof mount>
  /** No relay's address, so Radio refuses to mark it before it would ask anybody. */
  const noRelay = 'no relay'
  const refused: string[] = []
  const sent = new Set<string>()
  const transport: RadioTransport = {
    async call(op, request) {
      // A quote with either of these would show Radio's own alert to whoever is at this computer.
      if (op === 'quote_post' && (request?.network !== undefined || request?.assistants_may_read)) throw new Error('this quote would ask the person')
      // Radio asks about every mark of a network it knows, about this computer's name there, and about leaving or deleting it.
      if (['network_scope_set', 'network_direct_set', 'network_work_together_set', 'network_name_set', 'network_leave', 'network_forget', 'network_left_delete'].includes(op) && request?.network !== nowhere) throw new Error('this change would ask the person')
      // So would a mark of any relay.
      if (op === 'network_relay_known' && request?.url !== undefined && request.url !== noRelay) throw new Error('this mark would ask the person')
      const reason = refusal(op, request)
      if (reason === null) { sent.add(op); return radio.call(op, request) }
      refused.push(reason)
      return { ok: false, error: 'not allowed' }
    },
  }
  async function app(op: string, request: Record<string, unknown>) {
    const answer = await radio.call(op, request)
    expect(answer, op).toMatchObject({ ok: true })
    return answer
  }
  const until = (check: () => void) => vi.waitFor(check, { timeout: 20_000, interval: 50 })
  const open = async (tab: string) => { await named('.nav-link', tab).trigger('click') }
  function named(selector: string, text: string) {
    const found = wrapper.findAll(selector).find((item) => item.text().includes(text))
    expect(found, `${selector} with ${text}`).toBeDefined()
    return found!
  }

  beforeAll(async () => {
    radio = await startRadio(daemon!, 'test-host')
    version = (await app('hello', {})).radio
    radio.recordInstall('lantern')
    await app('register', { app: 'lantern', app_version: '1.0.0', members: [juniper, { kind: 'helper', name: 'fern' }] })
    await app('create_room', { room: 'garden', title: 'Garden' })
    await app('post', { room: 'garden', author: juniper, body: 'Hello garden' })
    await app('deliberation_convene', {
      room: 'council', title: 'Council', author: { kind: 'human', name: 'sam' }, kind: 'list', n: 2,
      seats: [juniper, { kind: 'helper', name: 'fern' }],
    })
  }, 60_000)
  afterAll(async () => { await radio?.remove() })
  beforeEach(() => {
    localStorage.clear()
    wrapper = mount(RadioScreen, {
      attachTo: document.body, props: { words }, global: { provide: { [radioTransport.key as symbol]: transport } },
    })
  })
  afterEach(() => {
    wrapper.unmount()
    expect(refused).toEqual([])
  })

  it('shows the running Radio and what an app’s agent posted', async () => {
    await until(() => {
      expect(wrapper.get('.status').text()).toBe('Running')
      expect(wrapper.text()).toContain(`Version ${version} · used by lantern`)
      named('.list-group-item', 'Garden')
    })
    await named('.list-group-item', 'Garden').trigger('click')
    await until(() => {
      expect(wrapper.get('.chat-bubble').text()).toContain('Hello garden')
      expect(wrapper.get('.chat-bubble-author').text()).toBe('juniper · helper')
    })
  })

  it('opens a room and posts in it as the person', async () => {
    await until(() => named('button', 'New room'))
    await named('button', 'New room').trigger('click')
    await wrapper.get('form input').setValue('Tool shed')
    await wrapper.get('form').trigger('submit')
    await until(() => expect(wrapper.find('.col-lg-8 .card-title').text()).toBe('Tool shed'))
    await wrapper.get('textarea').setValue('Is the rake back?')
    await named('button', 'Send').trigger('click')
    await until(() => expect(wrapper.get('.chat-bubble-me').text()).toContain('Is the rake back?'))
    const { messages } = await app('read', { room: 'tool-shed' })
    expect(messages).toMatchObject([{ kind: 'post', author: { kind: 'human', name: 'sam' }, body: 'Is the rake back?' }])
  })

  it('shows a panel an app convened', async () => {
    await open('Panels')
    await until(() => expect(named('.list-group-item', 'Council').text()).toContain('Round 1 · 0 of 2 have posted'))
    await named('.list-group-item', 'Council').trigger('click')
    await until(() => {
      expect(wrapper.text()).toContain('juniper')
      expect(wrapper.text()).toContain('fern')
    })
    expect(wrapper.find('.alert').exists()).toBe(false)
  })

  it('says that this computer is in no network', async () => {
    await open('Networks')
    await until(() => {
      expect(wrapper.get('.empty').text()).toContain('This computer is in no network yet')
    })
    expect(wrapper.find('.alert').exists()).toBe(false)
  })

  it('starts a network from the screen, and says where Radio wrote its recovery key', async () => {
    await open('Networks')
    const start = async (button: string, name: string) => {
      await until(() => named('button', button))
      await named('button', button).trigger('click')
      await until(() => expect(wrapper.find('form input[type=text]').exists()).toBe(true))
      await wrapper.get('form input[type=text]').setValue(name)
      await wrapper.get('form').trigger('submit')
      await until(() => expect(wrapper.find('form').exists()).toBe(false))
      expect(wrapper.get('[data-recovery-key] .card-title').text()).toBe(`${name} is started`)
      return wrapper.get<HTMLInputElement>('[data-recovery-key] input[readonly]').element.value
    }
    // Radio answers a real path, and macOS keeps `/tmp` behind a link.
    const home = realpathSync(radio.home)
    const own = await start('Start a network', 'home')
    expect(own).toBe(join(home, '.config/radio/recovery.key'))
    const other = await start('Start', 'shed')
    const { networks } = await app('network_list', {})
    expect(networks).toMatchObject([{ name: 'home', scope: 'personal', state: 'member' }, { name: 'shed', scope: 'internal', state: 'member' }])
    expect(other).toBe(join(home, '.config/radio/networks', `${networks[1].id}.recovery.key`))
    // What the screen says of a refusal goes by these words.
    await expect(startNetwork(transport, 'personal', 'home')).rejects.toThrow('already in a personal network')
    await expect(startNetwork(transport, 'internal', 'Not a name')).rejects.toThrow('not a network name')
  })

  it('makes and cancels a code once this computer is in a network of its own', async () => {
    await open('Networks')
    await until(() => expect(wrapper.get('td[colspan="4"]').text()).toBe('No other computers yet. Add one with a code.'))
    await named('button', 'Add a computer').trigger('click')
    await until(() => expect(wrapper.text()).toContain('Works once. Expires in 15 minutes.'))
    expect((await app('code_list', {})).codes).toHaveLength(1)
    await named('button', 'Cancel this code').trigger('click')
    await until(() => expect(wrapper.text()).not.toContain('Cancel this code'))
    expect((await app('code_list', {})).codes).toEqual([])
  })

  it('shows a network’s room and its deliberation, whose computer wrote there, and who the person would post as', async () => {
    const { network } = await app('network_init', { name: 'grove', scope: 'internal' })
    await app('create_room', { room: 'swap', title: 'Swap', network: network.id, author: juniper })
    await app('post', { room: 'swap', author: juniper, body: 'Bean seeds here', networks: true })
    await app('status_set', { room: 'swap', author: juniper, key: 'mood', line: 'Ready', networks: true })
    await app('deliberation_convene', { room: 'beds', title: 'Beds', network: network.id, author: juniper, kind: 'list', n: 2, seats: [juniper, { kind: 'helper', name: 'fern' }] })
    await until(() => expect(named('.list-group-item', 'Swap').text()).toContain('juniper · helper'))
    expect(named('.list-group-header', 'grove').text()).toContain('Internal')
    await named('.list-group-item', 'Swap').trigger('click')
    await until(() => {
      expect(wrapper.get('.chat-bubble').text()).toContain('Bean seeds here')
      expect(wrapper.get('.chat-bubble .font-monospace').text()).toMatch(/^[0-9a-f]{16}$/)
      expect(wrapper.get('.card-body.border-bottom .badge').text()).toBe('mood · Ready · juniper · helper')
      expect(wrapper.get('.card-body.border-bottom .font-monospace').text()).toMatch(/^[0-9a-f]{16}$/)
    })
    expect(wrapper.get('.col-lg-8 .card-header').text()).toContain('grove · relay only')
    // Nothing here is sent: Radio would ask the person at this computer in a real alert.
    await until(() => expect(wrapper.get('.col-lg-8 .card-footer .form-hint').text()).toMatch(/^You post as “sam” from this computer, which has no name in\s+grove\. Radio asks you first, in its own alert\.$/))
    await until(() => expect(named('.list-group-item', 'Beds').text()).toContain('Round 1'))
    await named('.list-group-item', 'Beds').trigger('click')
    await until(() => expect(wrapper.get('.col-lg-8 .card-header').text()).toContain('grove'))
    expect(wrapper.find('.alert-danger').exists()).toBe(false)
    await until(() => expect(wrapper.get('.col-lg-8 .card-footer .form-hint').text()).toContain('has no name in'))
  })

  it('shows a network’s page: how it is treated, who is in it and what it links with', async () => {
    await open('Networks')
    await until(() => expect(named('.network-list .list-group-item', 'grove').text()).toContain('1 computer · Relay only'))
    expect(named('.network-list .list-group-item', 'Your computers').text()).toContain('Personal')
    await named('.network-list .list-group-item', 'grove').trigger('click')
    await until(() => {
      const page = wrapper.get('.network-page').text()
      for (const said of ['Internal', 'This computer has no name in', 'no name', 'this computer', 'None.', 'Off.']) expect(page).toContain(said)
      expect(wrapper.get('.network-page .list-group-item .font-monospace').text()).toMatch(/^[0-9a-f]{16}$/)
    })
    await until(() => expect(named('.network-page .card', 'radio network relay add').text()).toMatch(/None\. Until\s+grove\s+has one/))
    expect(wrapper.find('[role=alert]').exists()).toBe(false)
    for (const known of [true, false]) await expect(askRelayMark(transport, noRelay, known)).rejects.toThrow('not a relay address')
  })

  it('offers to change how this computer stands in a network, which Radio refuses for one it isn’t in', async () => {
    await app('network_init', { name: 'paddock', scope: 'internal' })
    await open('Networks')
    await until(() => named('.network-list .list-group-item', 'paddock'))
    await named('.network-list .list-group-item', 'paddock').trigger('click')
    await until(() => named('.network-page button', 'Give it a name'))
    named('.network-page button', 'Leave paddock')
    // None is asked for on a network this Radio knows: it would ask the person at this computer in a real alert.
    const marks: Mark[] = [{ kind: 'scope', scope: 'external' }, { kind: 'direct', port: 7400 }, { kind: 'direct', port: null }, { kind: 'together', on: true },
      { kind: 'name', name: 'Sam at home' }, { kind: 'leaving' }, { kind: 'deleting' }]
    for (const mark of marks) await expect(askMark(transport, nowhere, mark)).rejects.toThrow('no such network')
    await expect(askDeleteKept(transport, nowhere)).rejects.toThrow('no such network')
  })

  it('lists what a member drafted for the person’s review, with its exact text', async () => {
    const { network } = await app('network_init', { name: 'terrace', scope: 'internal' })
    await app('create_room', { room: 'pots', title: 'Pots', network: network.id, author: juniper })
    const post = await app('post', { room: 'pots', author: juniper, body: 'Which pots\nlast longest?', networks: true, drafted_from: 'local', leak_check: 'passed' })
    expect(post.held).toBe(true)
    await app('deliberation_convene', { room: 'soil', title: 'Which soil?', network: network.id, author: juniper, kind: 'list', n: 2, seats: [juniper, { kind: 'helper', name: 'fern' }], drafted_from: 'local' })
    await until(() => expect(wrapper.find('[data-held]').exists()).toBe(true))
    await until(() => expect(named('[data-held] button', 'Pots').text()).toContain('leak check passed'))
    expect(named('[data-held] button', 'Which soil?').text()).toContain('no leak check')
    await named('[data-held] button', 'Pots').trigger('click')
    expect(wrapper.get('[data-review]').text()).toContain('This computer')
    expect((wrapper.get('[data-review] textarea').element as HTMLTextAreaElement).value).toBe('Which pots\nlast longest?')
    // Neither button is pressed: Radio would ask the person at this computer in a real alert.
    const gone = '0'.repeat(32)
    await expect(askApprove(transport, gone, { as: { kind: 'human', name: 'sam' }, edited: { body: 'Edited', leakCheck: 'passed' } })).rejects.toThrow('no such held post')
    await expect(askDecline(transport, gone)).rejects.toThrow('no such held post')
  })

  it('opens a room among the person’s own computers and posts in it, and only there', async () => {
    const { networks } = await app('network_list', {})
    const personal = networks.find((network: { scope: string }) => network.scope === 'personal').id
    await open('Rooms')
    await until(() => named('button', 'New room'))
    await named('button', 'New room').trigger('click')
    await until(() => expect(wrapper.find('form select').exists()).toBe(true))
    await wrapper.get('form input').setValue('Trip')
    await wrapper.get('form select').setValue(personal)
    await wrapper.get('form').trigger('submit')
    await until(() => expect(wrapper.find('.col-lg-8 .card-title').text()).toBe('Trip'))
    expect(wrapper.get('.card-footer .form-hint').text()).toContain('all of your computers in this network show it')
    await wrapper.get('textarea').setValue('Tickets are booked')
    await named('button', 'Send').trigger('click')
    await until(() => expect(wrapper.get('.chat-bubble-me').text()).toContain('Tickets are booked'))
    expect(await app('read', { room: 'trip', networks: true })).toMatchObject({ room_network: personal, messages: [{ kind: 'post', author: { kind: 'human', name: 'sam' }, body: 'Tickets are booked' }] })
    // Refused before Radio would ask anybody: the room of that id is another network's.
    await expect(postAsPerson(transport, { id: 'swap', network: personal }, 'sam', 'Hello')).rejects.toThrow('the room is in another network')
  })

  it('has a step on links refused as Radio words it', async () => {
    const { networks } = await app('network_list', {})
    const personal = networks.find((network: { scope: string }) => network.scope === 'personal').id
    const [computer, entry] = ['c'.repeat(64), 'e'.repeat(64)]
    // Each names what doesn't exist, so Radio refuses it before it would ask the person at this computer.
    await expect(takeStep(transport, personal, { kind: 'ask', other: 'f'.repeat(64) })).rejects.toThrow('no such network')
    await expect(takeStep(transport, personal, { kind: 'agree', computer, entry })).rejects.toThrow("that network didn't ask to link")
    await expect(takeStep(transport, personal, { kind: 'mark', entry, scope: 'internal' })).rejects.toThrow("the network isn't linked with that one, and hasn't asked it")
    await expect(takeStep(transport, personal, { kind: 'decline', computer, entry })).rejects.toThrow("that network didn't ask to link")
    await expect(takeStep(transport, personal, { kind: 'unlink', entry })).rejects.toThrow("the network isn't linked with that one, and hasn't asked it")
  })

  it('draws a quote the person brought in from another network', async () => {
    const { network } = await app('network_init', { name: 'orchard', scope: 'internal' })
    await app('create_room', { room: 'seed-swap', title: 'Seed swap', network: network.id, author: juniper })
    for (const body of ['Any shade-tolerant greens?', 'Not this one', 'Sorrel comes back every spring.']) {
      await app('post', { room: 'seed-swap', author: juniper, body, networks: true })
    }
    await app('create_room', { room: 'hearth', title: 'Hearth' })
    const brought = await app('quote_post', { from: 'seed-swap', messages: [1, 3], room: 'hearth', author: { kind: 'human', name: 'sam' }, note: 'For the north bed' })
    expect(brought.confirming).toBeUndefined()
    await open('Rooms')
    await until(() => expect(named('.list-group-item', 'Hearth').text()).toContain('You brought in 2 messages'))
    await named('.list-group-item', 'Hearth').trigger('click')
    await until(() => expect(wrapper.findAll('blockquote > p').map((said) => said.text())).toEqual(['Any shade-tolerant greens?', 'Sorrel comes back every spring.']))
    const bubble = wrapper.get('.chat-bubble')
    for (const text of ['Internal', 'people only', 'For the north bed', '“juniper” · “helper”', 'From orchard, room “Seed swap”', '1 message between them left out']) expect(bubble.text()).toContain(text)
    expect(bubble.findAll('blockquote .font-monospace').map((key) => key.text())).toEqual([expect.stringMatching(/^[0-9a-f]{16}$/), expect.stringMatching(/^[0-9a-f]{16}$/)])
  })

  it('brings messages and a result of a network’s rooms into a room of this computer', async () => {
    const { network } = await app('network_init', { name: 'allotment', scope: 'internal' })
    const [fern, moss] = ['fern', 'moss'].map((name) => ({ kind: 'helper', name }))
    await app('register', { app: 'lantern', app_version: '1.0.0', members: [juniper, fern, moss] })
    await app('create_room', { room: 'plot', title: 'Plot', network: network.id, author: juniper })
    for (const body of ['Who has a spare rake?', 'Not me', 'There is one in the shed.']) await app('post', { room: 'plot', author: juniper, body, networks: true })
    await app('create_room', { room: 'porch', title: 'Porch' })
    await app('deliberation_convene', { room: 'paths', title: 'Paths', network: network.id, author: juniper, kind: 'list', n: 1, seats: [juniper, fern] })
    for (const author of [juniper, fern!]) await app('deliberation_turn', { room: 'paths', author, networks: true, body: 'Gravel\n```deliberation\nposition: agree\nitems: ["Gravel"]\n```' })
    // The dialog is drawn at the end of the page, outside the screen. Never a tick here, nor an internal room: Radio would ask the person at this computer in a real alert.
    const dialog = () => document.querySelector('[role=dialog]')
    const press = (text: string) => { [...dialog()!.querySelectorAll('button')].find((item) => item.textContent!.trim() === text)!.click() }
    const post = async () => {
      await until(() => expect(dialog()?.querySelector('select')).toBeTruthy())
      const select = dialog()!.querySelector('select')!
      // An internal network's room takes nothing of another one's.
      expect([...select.options].map((item) => item.textContent).join()).not.toContain('(internal)')
      select.value = 'porch'
      select.dispatchEvent(new Event('change'))
      await until(() => expect([...dialog()!.querySelectorAll('button')].find((item) => item.textContent!.trim() === 'Post the quote')!.disabled).toBe(false))
      press('Post the quote')
      await until(() => expect(dialog()!.querySelector('[role=status]')?.textContent?.trim()).toBe('The quote is in “Porch”.'))
      press('Close')
    }
    await open('Rooms')
    await until(() => expect(named('.list-group-item', 'Plot').text()).toContain('There is one in the shed.'))
    await named('.list-group-item', 'Plot').trigger('click')
    await until(() => expect(wrapper.findAll('.chat-bubble')).toHaveLength(3))
    await named('button', 'Select messages').trigger('click')
    for (const at of [0, 2]) await wrapper.findAll('.col-lg-8 label input')[at]!.setValue(true)
    await named('button', 'Bring back…').trigger('click')
    expect(dialog()!.textContent).toContain('1 message between them left out')
    await post()
    await until(() => expect(named('.list-group-item', 'Paths').text()).toContain('Gravel'))
    await named('.list-group-item', 'Paths').trigger('click')
    await until(() => named('button', 'Bring back…'))
    await named('button', 'Bring back…').trigger('click')
    await post()
    const { messages } = await app('read', { room: 'porch', reader: { kind: 'human', name: 'sam' } })
    expect(messages).toMatchObject([
      { kind: 'quote', author: { kind: 'human', name: 'sam' }, quote: { network: network.id, room: 'plot', left_out: 1, assistants_may_read: false, messages: [{ seq: 1, body: 'Who has a spare rake?' }, { seq: 3, body: 'There is one in the shed.' }] } },
      { kind: 'quote', quote: { room: 'paths', result: { outcome: 'agreed', answer: ['Gravel'] } } },
    ])
    // Radio's own rule, which the list of rooms follows, asked with rooms that never make it ask the person.
    await expect(bringIn(transport, { id: 'garden', network: 'local' }, { messages: [1] }, { id: 'porch', network: 'local' }, 'sam', { note: '', assistantsMayRead: false }))
      .rejects.toThrow("a quote comes only from a less trusted network's room")
  })

  it('draws a deliberation’s result the person brought in from another network', async () => {
    const { network } = await app('network_init', { name: 'meadow', scope: 'internal' })
    const [fern, moss] = ['fern', 'moss'].map((name) => ({ kind: 'helper', name }))
    await app('register', { app: 'lantern', app_version: '1.0.0', members: [juniper, fern, moss] })
    await app('deliberation_convene', { room: 'shade', title: 'Shade', network: network.id, author: juniper, kind: 'list', n: 2, seats: [juniper, fern, moss] })
    const turn = (author: typeof juniper, said: string, items: string[]) => app('deliberation_turn', {
      room: 'shade', author, networks: true, body: `${said}\n\`\`\`deliberation\nposition: agree\nitems: ${JSON.stringify(items)}\n\`\`\``,
    })
    const bring = () => app('quote_post', { from: 'shade', result: true, room: 'hedge', author: { kind: 'human', name: 'sam' } })
    await app('create_room', { room: 'hedge', title: 'Hedge' })
    await turn(juniper, 'Greens first', ['Sorrel', 'Chard'])
    await turn(fern!, 'Lettuce', ['Lettuce', 'Purslane'])
    // One seat stays silent, so another closes the round without it.
    await app('deliberation_step', { room: 'shade', author: juniper, networks: true })
    await bring()
    for (const seat of [juniper, fern!, moss!]) await turn(seat, 'Greens it is', ['Sorrel', 'Chard'])
    await bring()
    await open('Rooms')
    await until(() => expect(named('.list-group-item', 'Hedge').text()).toContain('You brought in a result'))
    await named('.list-group-item', 'Hedge').trigger('click')
    await until(() => expect(wrapper.findAll('.chat-bubble')).toHaveLength(2))
    const [stood, agreed] = wrapper.findAll('.chat-bubble')
    for (const text of ['A proposal, not a decision. Nothing was agreed after 1 round.', 'No turn in a finished round: “moss”']) expect(stood!.text()).toContain(text)
    expect(stood!.text()).not.toContain('Answer')
    expect(stood!.findAll('blockquote footer bdi').map((name) => name.text())).toEqual(['“juniper”', '“fern”'])
    for (const text of ['A proposal, not a decision. Agreed after 2 rounds.', 'Answer', 'From meadow, room “Shade”']) expect(agreed!.text()).toContain(text)
    const parts = (said: { findAll(selector: string): { text(): string }[] }) => said.findAll(':scope > p, li').map((part) => part.text())
    expect(stood!.findAll('blockquote').map(parts)).toEqual([['Greens first', 'Sorrel', 'Chard'], ['Lettuce', 'Lettuce', 'Purslane']])
    expect(agreed!.findAll('blockquote').map(parts)).toEqual([['Sorrel', 'Chard'], ...Array(3).fill(['Greens it is', 'Sorrel', 'Chard'])])
    expect(agreed!.findAll('blockquote footer')).toHaveLength(3)
    expect(agreed!.text()).not.toContain('No turn')
  })

  it('joins no network with a code Radio refuses, and says why', async () => {
    const hex = (letter: string) => letter.repeat(64)
    // A real key and a real secret's length, or Radio would refuse the code before it looks at the relay.
    const key = (await app('id', {})).id as string
    const code = `rn1.${hex('b')}.${key}.${'A'.repeat(43)}.${Buffer.from(JSON.stringify({ relays: ['https://relay.example/'] })).toString('base64url')}`
    await named('button', 'Join a network').trigger('click')
    await until(() => expect(wrapper.find('form').exists()).toBe(true))
    const [typed, name] = wrapper.findAll('form input')
    await typed!.setValue(code)
    await name!.setValue('Jordan')
    await wrapper.get('form').trigger('submit')
    await until(() => expect(wrapper.text()).toContain("Not yet: a relay that isn't marked as yours"))
    await typed!.setValue(code.replace('A'.repeat(43), 'A'.repeat(42)))
    await wrapper.get('form').trigger('submit')
    await until(() => expect(wrapper.get('form [role=alert]').text()).toContain("This isn't a whole invite code"))
    const { networks } = await app('network_list', {})
    expect(networks.map((network: { id: string }) => network.id)).not.toContain(hex('b'))
  })

  it('makes, lists and cancels an invite code for a network, and says what Radio says of somebody who doesn’t wait', async () => {
    const { network } = await app('network_init', { name: 'hedgerow', scope: 'internal' })
    await open('Networks')
    await until(() => expect(named('.network-list .list-group-item', 'hedgerow').text()).toContain('1 computer'))
    await named('.network-list .list-group-item', 'hedgerow').trigger('click')
    await until(() => expect(sent.has('network_computer_list')).toBe(true))
    await named('button', 'Invite code').trigger('click')
    await wrapper.get('.invite-form input').setValue('3')
    await wrapper.get('.invite-form').trigger('submit')
    await until(() => expect(wrapper.get('.invite-code').text()).toMatch(new RegExp(`^rn1\\.${network.id}\\.`)))
    // It was made without a relay, which the code itself says.
    expect(wrapper.get('.network-page [role=alert]').text()).toContain('no relay yet')
    const { codes } = await app('network_code_list', { network: network.id })
    expect(codes).toMatchObject([{ uses: 3 }])
    await named('button', 'Done').trigger('click')
    await named('button', 'Invite code').trigger('click')
    await until(() => expect(wrapper.get('.network-page').text()).toContain('3 people can still ask with it. Runs out in 30 minutes.'))
    await named('button', 'Cancel this code').trigger('click')
    await until(() => expect(wrapper.get('.network-page').text()).not.toContain('can still ask with it'))
    expect((await app('network_code_list', { network: network.id })).codes).toEqual([])
    // Nobody waits here, which takes a second computer, so Radio says no to all four.
    const stranger = (await app('id', {})).id as string
    for (const act of [letIn, refuseToLetIn]) {
      await expect(act(transport, network.id, stranger).catch((reason) => { throw standingWords(reason, 'hedgerow') })).rejects.toBe("They don't wait here any more.")
    }
    for (const act of [vouchFor, takeBackVouch]) {
      await expect(act(transport, network.id, stranger, 'Lee Park').catch((reason) => { throw standingWords(reason, 'hedgerow') })).rejects.toBe("They aren't in hedgerow any more.")
    }
    expect(wrapper.find('.network-page [role=alert]').exists()).toBe(false)
  })

  it('shows Radio’s status and its own log', async () => {
    await open('Status and log')
    await until(() => {
      expect(wrapper.get('.datagrid').text()).toContain('Running')
      expect(wrapper.get('.datagrid').text()).toContain(version)
      expect(wrapper.get('pre').text()).toContain('serve bound socket="radio.sock"')
    })
  })

  it('sent this Radio every op on the list but those that need a second computer', () => {
    expect(screenOps.filter((op) => !sent.has(op)).sort())
      .toEqual(['computer_accept', 'computer_block', 'computer_remove', 'computer_trust'])
  })

  // Last: it stops the daemon the tests above share.
  it('says so when Radio stops', async () => {
    await until(() => expect(wrapper.get('.status').text()).toBe('Running'))
    await radio.stop()
    await until(() => expect(wrapper.get('[role=alert]').text()).toContain("Radio isn't running"))
  })
})
