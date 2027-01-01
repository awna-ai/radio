<script setup lang="ts">
import { computed, watch } from 'vue'
import { networkLabel } from '../networks'
import { radioTransport, type Computer } from '../transport'
import type { Join } from './useJoin'
import type { Start } from './useStart'
import { useNetworks } from './useNetworks'
import { useMarks } from './useMarks'
import { useRelays } from './useRelays'
import Computers from './Computers.vue'
import JoinNetwork from './JoinNetwork.vue'
import KeptNetworks from './KeptNetworks.vue'
import LostStart from './LostStart.vue'
import NetworkLinks from './NetworkLinks.vue'
import NetworkList from './NetworkList.vue'
import NetworkPage from './NetworkPage.vue'
import NotRunning from './NotRunning.vue'
import RecoveryKey from './RecoveryKey.vue'
import StartNetwork from './StartNetwork.vue'
import WhatGoesWhere from './WhatGoesWhere.vue'
const props = defineProps<{ apps: string[]; /** The person's other computers, or null in no network of theirs. */ computers: Computer[] | null; join: Join; start: Start; onStartRadio?: () => unknown }>()
const emit = defineEmits<{ changed: []; log: [] }>()
const transport = radioTransport.useBackend()
const { networks, personal, others, shown, sharedComputer, error, details, select, readNow, readPeopleNow, readAgain, linking } = useNetworks(transport, () => emit('changed'))
const all = computed(() => networks.value ?? [])
const marks = useMarks(transport, () => all.value, id => details.value.get(id)?.people?.find(person => person.own)?.participant.name)
// Radio's list doesn't hold the names, so a name that waits for the person is looked for with each poll of it.
watch(networks, list => { for (const { id } of list ?? []) if (marks.of(id, 'name').asked) readPeopleNow(id) })
const listed = computed(() => networks.value?.map(network => `${network.id} ${network.state}`).join() ?? null)
const label = computed(() => shown.value ? networkLabel(shown.value.id, all.value) : '')
function showJoined(id: string): void { props.join.close(); select(id) }
// A network that was just started has its page as soon as Radio lists it.
watch(() => props.start.started, started => { if (started) readNow() })
watch([networks, () => props.start.started], ([list, started]) => {
  if (!started || !list?.some(network => network.id === started.id)) return
  select(started.id === personal.value?.id ? null : started.id)
  props.start.close()
}, { immediate: true })
/** The recovery key to save of the network shown. */
const recovery = computed(() => props.start.keys.find(file => file.id === (shown.value ?? personal.value)?.id))
/** Here and not on the network's page, so what waits for the person's yes stays while they look at another network. */
const relays = useRelays(transport, () => shown.value?.state === 'member' && ['internal', 'external'].includes(shown.value.scope) ? shown.value.id : null)
const links = computed(() => personal.value ? details.value.get(personal.value.id) : undefined)
</script>

<template>
  <NotRunning v-if="networks === null && error?.kind === 'unreachable'" :error="error" what="Networks" description="Your networks are saved, but none can connect until Radio starts again." :on-start-radio="onStartRadio" @log="emit('log')" />
  <JoinNetwork v-else-if="join.open" :join="join" :networks="networks" :error="error?.message ?? null" :shared-computer="sharedComputer" @show="showJoined" />
  <StartNetwork v-else-if="start.open" :start="start" :networks="networks" :personal="personal" :error="error?.message ?? null" :shared-computer="sharedComputer" />
  <template v-else>
    <LostStart v-for="lost in start.lost" :key="`${lost.scope} ${lost.name}`" class="mb-3" :lost="lost" @close="start.forget(lost)" />
    <WhatGoesWhere />
    <div class="row row-cards">
      <div class="col-12 col-lg-4">
        <NetworkList :networks="all" :personal="personal" :others="others" :computers="props.computers" :details="details" :selected="shown?.id ?? null" :loading="networks === null && error === null" :error="error?.message ?? null" :join="join.news" :keys="start.keys" :shared-computer="sharedComputer" @select="select" @open-start="start.show()" @open-join="join.show()" />
        <KeptNetworks :listed="listed" :shared-computer="sharedComputer" />
      </div>
      <div class="col-12 col-lg-8">
        <RecoveryKey v-if="recovery" :key="recovery.id" :file="recovery" @saved="start.saved(recovery.id)" />
        <NetworkPage v-if="shown" :key="shown.id" :network="shown" :label="label" :networks="all" :detail="details.get(shown.id)" :marks="marks" :linking="linking" :relays="relays" :shared-computer="sharedComputer" @people="readAgain('people', shown.id)" />
        <template v-else>
          <Computers :apps="props.apps" :shared="sharedComputer" :nowhere="networks?.length === 0 && !sharedComputer" :on-start-radio="onStartRadio" @changed="emit('changed')" @log="emit('log')" @open-start="start.show()" @open-join="join.show()" />
          <NetworkLinks v-if="personal" :key="personal.id" class="mt-3" :network="personal" label="Your personal network" :networks="all" :links="links?.links" :asks="links?.asks" :linking="linking" :error="links?.linksError ?? null" :shared-computer="sharedComputer" />
        </template>
      </div>
    </div>
  </template>
</template>
