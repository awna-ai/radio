import { mount } from '@vue/test-utils'
import { afterAll, beforeAll, beforeEach, afterEach, describe, expect, it, vi } from 'vitest'
import { RadioScreen, radioTransport, type RadioTransport } from '../src/index'
import { daemon, startRadio, type LiveRadio } from './live-radio'
import { screenOps } from './screen-ops'

it('refuses a strict run that has no daemon, instead of skipping the test below', async () => {
  vi.resetModules()
  vi.stubEnv('RADIO_UI_DAEMON', '')
  vi.stubEnv('RADIO_STRICT', '1')
  try { await expect(import('./live-radio')).rejects.toThrow('does not name a built radio') } finally { vi.unstubAllEnvs() }
})

// Every other test replays recorded answers. Here the screen talks to the daemon the gate just built, over
// its socket, as in an app: through a transport that forwards only the ops the README lists.
describe.skipIf(!daemon)('the screen on a live Radio', { timeout: 60_000 }, () => {
  const words = { deliberations: 'Panels', deliberation: 'Panel', thisComputer: 'this computer', person: 'sam' }
  const juniper = { kind: 'helper', name: 'juniper' }
  let radio: LiveRadio
  let version: string
  let wrapper: ReturnType<typeof mount>
  const refused: string[] = []
  const transport: RadioTransport = {
    async call(op, request) {
      if (screenOps.includes(op)) return radio.call(op, request)
      refused.push(op)
      return { ok: false, error: 'this app does not forward that op' }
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
      expect(wrapper.text()).toContain(`Version ${version} · this computer only`)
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

  it('shows this computer', async () => {
    await open('Computers')
    await until(() => expect(wrapper.get('tbody tr').text()).toContain('test-host'))
    expect(wrapper.find('.alert').exists()).toBe(false)
  })

  it('shows Radio’s status and its own log', async () => {
    await open('Status and log')
    await until(() => {
      expect(wrapper.get('.datagrid').text()).toContain('Running')
      expect(wrapper.get('.datagrid').text()).toContain(version)
      expect(wrapper.get('pre').text()).toContain('serve bound socket="radio.sock"')
    })
  })

  // Last: it stops the daemon the tests above share.
  it('says so when Radio stops', async () => {
    await until(() => expect(wrapper.get('.status').text()).toBe('Running'))
    await radio.stop()
    await until(() => expect(wrapper.get('[role=alert]').text()).toContain("Radio isn't running"))
  })
})
