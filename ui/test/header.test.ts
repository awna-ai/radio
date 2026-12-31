import { mount } from '@vue/test-utils'
import { expect, it } from 'vitest'
import Header from '../src/views/Header.vue'
import { radioWordsKey } from '../src/words'

it('emits only when a different header tab is selected', async () => {
  const wrapper = mount(Header, {
    props: { state: 'checking', about: null, computers: null, networks: [], tab: 'rooms' },
    global: { provide: { [radioWordsKey as symbol]: { deliberations: 'Panels', deliberation: 'Panel', thisComputer: 'this computer', person: 'sam' } } },
  })
  try {
    const tabs = wrapper.findAll('.nav-link')
    await tabs[0].trigger('click')
    expect(wrapper.emitted('update:tab')).toBeUndefined()
    await tabs[2].trigger('click')
    expect(wrapper.emitted('update:tab')).toEqual([['networks']])
  } finally {
    wrapper.unmount()
  }
})
