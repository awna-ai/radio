import { mount } from '@vue/test-utils'
import { describe, expect, it } from 'vitest'
import { Probe } from '../src/index'

describe('Probe', () => {
  it('says what state Radio is in', () => {
    const wrapper = mount(Probe, { props: { state: 'running' } })
    expect(wrapper.text()).toBe('Radio is running')
  })

  it('shows the state as text, never as markup', () => {
    const wrapper = mount(Probe, { props: { state: '<b>stopped</b>' } })
    expect(wrapper.find('b').exists()).toBe(false)
    expect(wrapper.text()).toBe('Radio is <b>stopped</b>')
  })
})
