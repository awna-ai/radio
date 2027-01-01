<script setup lang="ts">
import { computed, onMounted, reactive, ref } from 'vue'
import Header from './views/Header.vue'
import Rooms from './views/Rooms.vue'
import Panels from './views/Panels.vue'
import Networks from './views/Networks.vue'
import Status from './views/Status.vue'
import { noNetwork, radioTransport, readAbout, readComputers, RadioError, type About, type Computer } from './transport'
import { provideRadioWords, type RadioWords } from './words'
import type { BoundMember, LeakCheckPlace, OutsideConversation } from './held'
import type { RoomAt } from './rooms'
import { useJoin } from './views/useJoin'
import { useStart } from './views/useStart'
import type { PanelRef } from './views/usePanel'
import { readNetworks, type Network } from './networks'
import type { HeaderState, RadioTab } from './tabs'

const props = defineProps<{ words: RadioWords; onStartRadio?: () => unknown; onRestartRadio?: () => unknown; onOpenLog?: () => unknown
  /** The app's own leak check, over a text the person edited. */
  onLeakCheck?: (text: string, to: LeakCheckPlace) => unknown
  /** The app's members that are bound to a network, who may post there in the person's place. */
  members?: readonly BoundMember[]
  /** The external conversations the app started from the person's rooms. */
  outside?: readonly OutsideConversation[]
  /** Starts one from this room: the app asks what to say and where, and drafts it. */
  onAskOutside?: (room: RoomAt) => unknown }>()
const tab = defineModel<RadioTab>('tab', { default: 'rooms' })
provideRadioWords(reactive({
  get deliberations() { return props.words.deliberations },
  get deliberation() { return props.words.deliberation },
  get person() { return props.words.person },
  get thisComputer() { return props.words.thisComputer },
  get offSwitch() { return props.words.offSwitch },
}))
const transport = radioTransport.useBackend()
const panel = ref<PanelRef | null>(null)
function openPanel(room: PanelRef): void { panel.value = room; tab.value = 'deliberations' }
const state = ref<HeaderState>('checking')
const about = ref<About | null>(null)
const computers = ref<Computer[] | null>(null)
const networks = ref<Network[]>([])

const appNames = computed(() => about.value?.apps.map(app => app.app) ?? [])
async function readHeader(): Promise<void> {
  const [aboutResult, computersResult, networksResult] = await Promise.allSettled([readAbout(transport), readComputers(transport), readNetworks(transport)])
  if (aboutResult.status === 'fulfilled') {
    about.value = aboutResult.value
    state.value = about.value.state === 'running' ? 'running' : about.value.state === 'stopping' ? 'stopping' : 'unknown'
  } else {
    state.value = aboutResult.reason instanceof RadioError && aboutResult.reason.kind === 'unreachable'
      ? 'not-running' : 'unknown'
  }
  if (computersResult.status === 'fulfilled') computers.value = computersResult.value
  else if ((computersResult.reason as RadioError).message === noNetwork) computers.value = null
  if (networksResult.status === 'fulfilled') networks.value = networksResult.value
}
onMounted(readHeader)
const join = useJoin(transport, readHeader, () => tab.value === 'networks')
const start = useStart(transport, readHeader)
function openJoin(): void { start.close(); join.show(); tab.value = 'networks' }
</script>

<template>
  <div class="radio-screen">
    <Header v-model:tab="tab" :state="state" :about="about" :computers="computers" :networks="networks" @open-join="openJoin" />
    <section class="radio-view" :data-tab="tab">
      <Rooms v-if="tab === 'rooms'" :on-start-radio="props.onStartRadio" :on-leak-check="props.onLeakCheck" :members="props.members" :outside="props.outside" :on-ask-outside="props.onAskOutside" @log="tab = 'status'" @panel="openPanel" />
      <Panels v-else-if="tab === 'deliberations'" v-model:panel="panel" :on-start-radio="props.onStartRadio" @log="tab = 'status'" />
      <Networks v-else-if="tab === 'networks'" :apps="appNames" :computers="computers" :join="join" :start="start" :on-start-radio="props.onStartRadio" @changed="readHeader" @log="tab = 'status'" />
      <Status v-else-if="tab === 'status'" :on-restart-radio="props.onRestartRadio" :on-open-log="props.onOpenLog" @restarted="readHeader" />
    </section>
  </div>
</template>
