<script setup lang="ts">
import { onMounted, reactive, ref } from 'vue'
import Header from './views/Header.vue'
import Rooms from './views/Rooms.vue'
import Panels from './views/Panels.vue'
import { radioTransport, readAbout, readComputers, RadioError, type About, type Computer } from './transport'
import { provideRadioWords, type RadioWords } from './words'
import type { HeaderState, RadioTab } from './tabs'

const props = defineProps<{ words: RadioWords; onStartRadio?: () => unknown }>()
const tab = defineModel<RadioTab>('tab', { default: 'rooms' })
provideRadioWords(reactive({
  get deliberations() { return props.words.deliberations },
  get deliberation() { return props.words.deliberation },
  get person() { return props.words.person },
  get thisComputer() { return props.words.thisComputer },
}))
const transport = radioTransport.useBackend()
const panel = ref<string | null>(null)
function openPanel(room: string): void { panel.value = room; tab.value = 'deliberations' }
const state = ref<HeaderState>('checking')
const about = ref<About | null>(null)
const computers = ref<Computer[] | null>(null)

onMounted(async () => {
  const [aboutResult, computersResult] = await Promise.allSettled([readAbout(transport), readComputers(transport)])
  if (aboutResult.status === 'fulfilled') {
    about.value = aboutResult.value
    state.value = about.value.state === 'running' ? 'running' : about.value.state === 'stopping' ? 'stopping' : 'unknown'
  } else {
    state.value = aboutResult.reason instanceof RadioError && aboutResult.reason.kind === 'unreachable'
      ? 'not-running' : 'unknown'
  }
  if (computersResult.status === 'fulfilled') computers.value = computersResult.value
})
</script>

<template>
  <div class="radio-screen">
    <Header v-model:tab="tab" :state="state" :about="about" :computers="computers" />
    <section class="radio-view" :data-tab="tab">
      <Rooms v-if="tab === 'rooms'" :on-start-radio="props.onStartRadio" @log="tab = 'status'" @panel="openPanel" />
      <Panels v-else-if="tab === 'deliberations'" v-model:panel="panel" :on-start-radio="props.onStartRadio" @log="tab = 'status'" />
    </section>
  </div>
</template>
