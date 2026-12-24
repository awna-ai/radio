import { mount, flushPromises } from '@vue/test-utils'
import { defineComponent } from 'vue'
import { afterEach, describe, expect, it } from 'vitest'
import RadioScreen from '../src/RadioScreen.vue'
import { radioTransport, type RadioTransport } from '../src/transport'
import { useRadioWords } from '../src/words'
import { fixtureTransport } from './fake-transport'

const words = { deliberations: 'Panels', deliberation: 'Panel', thisComputer: 'this computer', person: 'sam' }
const about = { state: 'running', started_at: 1700000000, version: '0.3.0', installed_by: null, installed_version: null, apps: [] }
const mounted: ReturnType<typeof mount>[] = []
afterEach(() => { mounted.splice(0).forEach((wrapper) => wrapper.unmount()) })
function screen(fake: RadioTransport = fixtureTransport(), props = {}) {
  const wrapper = mount(RadioScreen, { props: { words, ...props }, global: { provide: { [radioTransport.key as symbol]: fake } } })
  mounted.push(wrapper)
  return wrapper
}
function tabs(wrapper: ReturnType<typeof screen>) { return wrapper.findAll('.nav-link') }
function detail(wrapper: ReturnType<typeof screen>) { return wrapper.find('.card.mb-3 .text-secondary.small').text() }

describe('Radio’s screen', () => {
  it('puts the host’s class on its single root', () => {
    const wrapper = screen(fixtureTransport(), { class: 'host-screen' })
    expect(wrapper.element.tagName).toBe('DIV')
    expect(wrapper.classes()).toEqual(expect.arrayContaining(['radio-screen', 'host-screen']))
  })
  it('shows the recorded running state and reads both ops', async () => {
    const fake = fixtureTransport()
    const wrapper = screen(fake)
    await flushPromises()
    expect(wrapper.get('.status').text()).toBe('Running')
    expect(wrapper.get('.status').classes()).toContain('status-green')
    expect(wrapper.find('.status-dot.status-dot-animated').exists()).toBe(true)
    expect(detail(wrapper)).toBe('Version 0.0.0 · this computer only')
    // The Rooms view also reads through the transport.
    expect(fake.calls).toEqual(expect.arrayContaining([{ op: 'about', request: undefined }, { op: 'computer_list', request: undefined }]))
  })
  it('claims nothing about other computers while this one is in no network of the person’s', async () => {
    const wrapper = screen(fixtureTransport({ computer_list: { ok: false, error: 'not in a fleet' } }))
    await flushPromises()
    expect(detail(wrapper)).toBe('Version 0.0.0')
  })
  it('hands the Computers tab the host’s place to start a network', async () => {
    const wrapper = screen(fixtureTransport({ computer_list: { ok: false, error: 'not in a fleet' } }), { tab: 'computers', words: { ...words, networkStart: 'Networks in the app' } })
    await flushPromises()
    expect(wrapper.get('td[colspan="4"]').text()).toContain('use Networks in the app.')
  })
  it('drops the other computers from the header once this one is removed', async () => {
    let answer: Record<string, unknown> = { ok: true, computers: [{ id: 'a', name: 'birch', state: 'accepted' }] }
    const wrapper = screen(fixtureTransport({ computer_list: () => answer, computer_block: { ok: false, error: 'not in a fleet' } }))
    await flushPromises()
    await tabs(wrapper)[2]!.trigger('click'); await flushPromises()
    expect(detail(wrapper)).toBe('Version 0.0.0 · this computer and 1 other computer')
    answer = { ok: false, error: 'not in a fleet' }
    await wrapper.findAll('tbody button').find((item) => item.text() === 'Block')!.trigger('click'); await flushPromises()
    expect(detail(wrapper)).toBe('Version 0.0.0')
    expect(wrapper.find('.alert').exists()).toBe(false)
  })
  it('shows checking until both reads settle', async () => {
    let finish!: (answer: unknown) => void
    const fake = fixtureTransport()
    const wrapper = screen({ call: (op) => op === 'computer_list' ? new Promise((resolve) => { finish = resolve }) : fake.call(op) })
    expect(wrapper.get('.status').text()).toBe('Checking')
    expect(wrapper.get('.status').classes()).toContain('status-secondary')
    expect(wrapper.find('.card.mb-3 .text-secondary.small').exists()).toBe(false)
    await flushPromises()
    expect(wrapper.get('.status').text()).toBe('Checking')
    finish({ ok: true, computers: [] })
    await flushPromises()
    expect(wrapper.get('.status').text()).toBe('Running')
  })
  it.each([
    [['Atlas', 'Birch'], 1, 'Version 0.3.0 · this computer and 1 other computer · used by Atlas and Birch'],
    [['Atlas', 'Birch', 'Cedar'], 2, 'Version 0.3.0 · this computer and 2 other computers · used by Atlas, Birch and Cedar'],
    [['Atlas'], 0, 'Version 0.3.0 · this computer only · used by Atlas'],
  ])('describes apps %j and accepted computers %i', async (apps, accepted, expected) => {
    const computers = Array.from({ length: accepted }, (_, index) => ({ id: String(index), state: 'accepted' }))
    computers.push({ id: 'pending', state: 'pending' })
    const wrapper = screen(fixtureTransport({ about: { ok: true, about: { ...about, apps: apps.map((app) => ({ app })) } }, computer_list: { ok: true, computers } }))
    await flushPromises()
    expect(detail(wrapper)).toBe(expected)
  })
  it('counts only the accepted computer beside pending, blocked, removed and left computers', async () => {
    const computers = ['accepted', 'pending', 'blocked', 'removed', 'left'].map((state) => ({ id: state, state }))
    const wrapper = screen(fixtureTransport({ computer_list: { ok: true, computers } }))
    await flushPromises()
    expect(detail(wrapper)).toBe('Version 0.0.0 · this computer and 1 other computer')
  })
  it('shows not running when Radio is unreachable', async () => {
    const wrapper = screen(fixtureTransport({ about: 'unreachable' }))
    await flushPromises()
    expect(wrapper.get('.status').text()).toBe('Not running')
    expect(wrapper.get('.status').classes()).toContain('status-red')
    expect(wrapper.text()).not.toContain('Version')
    expect(detail(wrapper)).toBe('this computer only')
  })
  it.each([
    [{ ok: false, error: 'refused' }, 'Unknown', 'secondary'],
    [{ ok: true, about: { ...about, state: 'stopping' } }, 'Stopping', 'yellow'],
    [{ ok: true, about: { ...about, state: 'other' } }, 'Unknown', 'secondary'],
    [{ ok: true, about: null }, 'Unknown', 'secondary'],
  ])('shows state %j as %s', async (answer, label, color) => {
    const wrapper = screen(fixtureTransport({ about: answer }))
    await flushPromises()
    expect(wrapper.get('.status').text()).toBe(label)
    expect(wrapper.get('.status').classes()).toContain(`status-${color}`)
    expect(wrapper.find('.status-dot').exists()).toBe(true)
    expect(wrapper.find('.card.mb-3 .status-dot-animated').exists()).toBe(false)
  })
  it('omits computers when that read fails', async () => {
    const wrapper = screen(fixtureTransport({ computer_list: 'unreachable' }))
    await flushPromises()
    expect(detail(wrapper)).toBe('Version 0.0.0')
  })
  it('omits the detail when neither read succeeds', async () => {
    const wrapper = screen(fixtureTransport({ about: 'unreachable', computer_list: 'unreachable' }))
    await flushPromises()
    expect(wrapper.find('.card.mb-3 .text-secondary.small').exists()).toBe(false)
  })
  it('shows four navigation tabs and the rooms region', () => {
    const wrapper = screen()
    expect(tabs(wrapper).map((tab) => tab.text())).toEqual(['Rooms', 'Panels', 'Computers', 'Status and log'])
    expect(tabs(wrapper).map((tab) => tab.attributes('aria-current'))).toEqual(['page', undefined, undefined, undefined])
    expect(tabs(wrapper).map((tab) => tab.classes().includes('active'))).toEqual([true, false, false, false])
    expect(wrapper.get('section.radio-view').attributes('data-tab')).toBe('rooms')
    expect(wrapper.get('section.radio-view').text()).toBe('RoomsLoading rooms…')
  })
  it('selects computers and emits the model update only when the tab changes', async () => {
    const wrapper = screen()
    await tabs(wrapper)[0].trigger('click')
    expect(wrapper.emitted('update:tab')).toBeUndefined()
    await tabs(wrapper)[2].trigger('click')
    expect(wrapper.emitted('update:tab')).toEqual([['computers']])
    expect(tabs(wrapper)[2].classes()).toContain('active')
    expect(tabs(wrapper)[2].attributes('aria-current')).toBe('page')
    expect(tabs(wrapper)[0].attributes('aria-current')).toBeUndefined()
    expect(wrapper.get('section').attributes('data-tab')).toBe('computers')
  })
  it('selects status with the header button', async () => {
    const wrapper = screen()
    await wrapper.get('.card-body button').trigger('click')
    expect(wrapper.emitted('update:tab')).toEqual([['status']])
    expect(tabs(wrapper)[3].classes()).toContain('active')
    expect(wrapper.get('section').attributes('data-tab')).toBe('status')
    await wrapper.get('.card-body button').trigger('click')
    expect(wrapper.emitted('update:tab')).toEqual([['status']])
  })
  it('takes the active tab from outside', async () => {
    const wrapper = screen(fixtureTransport(), { tab: 'status' })
    expect(tabs(wrapper)[3].classes()).toContain('active')
    expect(wrapper.get('section').attributes('data-tab')).toBe('status')
    await wrapper.setProps({ tab: 'computers' })
    expect(tabs(wrapper)[2].classes()).toContain('active')
  })
  it('uses the host’s words and updates them when the prop changes', async () => {
    const wrapper = screen(fixtureTransport(), { words: { ...words, deliberations: 'Debates' } })
    expect(tabs(wrapper)[1].text()).toBe('Debates')
    await wrapper.setProps({ words: { ...words, deliberations: 'Panels', thisComputer: 'this Mac' } })
    await flushPromises()
    expect(tabs(wrapper)[1].text()).toBe('Panels')
    expect(detail(wrapper)).toBe('Version 0.0.0 · this Mac only')
  })
  it('renders Radio’s strings as literal text', async () => {
    const wrapper = screen(fixtureTransport({ about: { ok: true, about: { ...about, version: '<i>1</i>', apps: [{ app: '<b>Atlas</b>' }] } } }))
    await flushPromises()
    expect(wrapper.find('b').exists()).toBe(false)
    expect(wrapper.find('i').exists()).toBe(false)
    expect(detail(wrapper)).toBe('Version <i>1</i> · this computer only · used by <b>Atlas</b>')
  })
  it('requires a host transport at mount', () => {
    expect(() => mount(RadioScreen, { props: { words } })).toThrow('no backend was provided')
  })
  it('requires words when a view is mounted outside the screen', () => {
    const View = defineComponent({ setup() { useRadioWords(); return () => null } })
    expect(() => mount(View)).toThrow('no words were provided')
  })
})

it('renders Computers and Status views and routes the computers log action', async () => {
  const wrapper = screen(fixtureTransport({ computer_list: 'unreachable' }), { tab: 'computers' }); await flushPromises()
  expect(wrapper.text()).toContain('Your computers are saved, but none can connect until Radio starts again.')
  await wrapper.findAll('button').find(b => b.text() === 'See the log')!.trigger('click'); await flushPromises()
  expect(wrapper.get('.radio-view').attributes('data-tab')).toBe('status'); expect(wrapper.get('.datagrid').text()).toContain('State')
})
it('refreshes both header reads when a computer changes and when Radio restarts', async () => {
  const fake = fixtureTransport({ computer_list: { ok: true, computers: [{ id: 'birch-id', name: 'birch', state: 'pending' }] }, computer_accept: { ok: true, computer: { id: 'birch-id', name: 'birch', state: 'accepted' } }, log_read: { ok: true, log: { lines: [], cursor: 0, more: false, reset: false } } })
  const wrapper = screen(fake, { tab: 'computers', onRestartRadio: () => undefined, onOpenLog: () => undefined, words: { ...words, offSwitch: 'Services in the app' } }); await flushPromises()
  expect(wrapper.find('.table-responsive').exists()).toBe(true)
  const before = fake.calls.filter(c => c.op === 'about').length
  await wrapper.findAll('button').find(b => b.text() === 'Accept')!.trigger('click'); await flushPromises()
  expect(fake.calls.filter(c => c.op === 'about')).toHaveLength(before + 1)
  const lists = fake.calls.filter(c => c.op === 'computer_list').length
  await wrapper.setProps({ tab: 'status' }); await flushPromises()
  expect(wrapper.find('.form-hint').text()).toContain('Services in the app')
  const status = wrapper.findComponent({ name: 'Status' }); status.vm.$emit('restarted'); await flushPromises()
  expect(fake.calls.filter(c => c.op === 'about')).toHaveLength(before + 3)
  expect(fake.calls.filter(c => c.op === 'computer_list')).toHaveLength(lists + 1)
  expect(wrapper.findAll('button').some(b => b.text() === 'Restart')).toBe(true)
  expect(wrapper.findAll('button').some(b => b.text() === 'Open the file')).toBe(true)
})
