<script setup lang="ts">
import { computed, ref } from 'vue'
import { apart, networkLabel, type Network } from '../networks'
import { deleteLeft, leaveNetwork, leftFiles, standingWords } from '../standing'
import { radioTransport, type Computer } from '../transport'
import type { Join } from './useJoin'
import { useNetworks } from './useNetworks'
import { useMarks } from './useMarks'
import Computers from './Computers.vue'
import JoinNetwork from './JoinNetwork.vue'
import KeptNetworks from './KeptNetworks.vue'
import NetworkLinks from './NetworkLinks.vue'
import NetworkList from './NetworkList.vue'
import NetworkPage from './NetworkPage.vue'
import NotRunning from './NotRunning.vue'
import WhatGoesWhere from './WhatGoesWhere.vue'
const props = defineProps<{ apps: string[]; /** The person's other computers, or null in no network of theirs. */ computers: Computer[] | null; join: Join; onStartRadio?: () => unknown }>()
const emit = defineEmits<{ changed: []; log: [] }>()
const transport = radioTransport.useBackend()
const { networks, personal, others, shown, sharedComputer, error, details, select, named, refresh, linking } = useNetworks(transport, () => emit('changed'))
const all = computed(() => networks.value ?? [])
const marks = useMarks(transport, () => all.value)
const listed = computed(() => networks.value?.map(network => `${network.id} ${network.state}`).join() ?? null)
const label = computed(() => shown.value ? networkLabel(shown.value.id, all.value) : '')
function showJoined(id: string): void { props.join.close(); select(id) }
const links = computed(() => personal.value ? details.value.get(personal.value.id) : undefined)
/** The network whose rooms Radio deleted, but not all of its files. Its page is gone by then. */
const halfDeleted = ref<string | null>(null)
/** Here and not in the page, which goes when the person opens another network before Radio answers. */
async function leave(network: Network, label: string): Promise<string | null> {
  const deletes = network.state === 'left'
  try {
    await (deletes ? deleteLeft : leaveNetwork)(transport, network.id)
    // A whole delete takes the files along that an earlier one left.
    if (deletes) halfDeleted.value = null
    return null
  } catch (reason) {
    if (deletes && await leftFiles(transport, network.id, reason)) halfDeleted.value = label
    return standingWords(reason, apart(label))
  } finally { void refresh() }
}
</script>

<template>
  <NotRunning v-if="networks === null && error?.kind === 'unreachable'" :error="error" what="Networks" description="Your networks are saved, but none can connect until Radio starts again." :on-start-radio="onStartRadio" @log="emit('log')" />
  <JoinNetwork v-else-if="join.open" :join="join" :networks="networks" :error="error?.message ?? null" :shared-computer="sharedComputer" @show="showJoined" />
  <template v-else>
    <WhatGoesWhere />
    <div class="row row-cards">
      <div class="col-12 col-lg-4">
        <NetworkList :networks="all" :personal="personal" :others="others" :computers="props.computers" :details="details" :selected="shown?.id ?? null" :loading="networks === null && error === null" :error="error?.message ?? null" :join="join.news" @select="select" @open-join="join.show()" />
        <KeptNetworks :listed="listed" :shared-computer="sharedComputer" />
      </div>
      <div class="col-12 col-lg-8">
        <div v-if="halfDeleted !== null" class="alert alert-danger alert-dismissible" role="alert">
          <div>Radio deleted the rooms of <bdi>{{ halfDeleted }}</bdi>, but couldn't delete all of its files, so its keys may still be on this computer.</div>
          <button type="button" class="btn-close" aria-label="Close" @click="halfDeleted = null" />
        </div>
        <NetworkPage v-if="shown" :key="shown.id" :network="shown" :label="label" :networks="all" :detail="details.get(shown.id)" :marks="marks" :linking="linking" :shared-computer="sharedComputer" @named="named(shown.id, $event)" :leave="() => leave(shown!, label)" />
        <template v-else>
          <Computers :apps="props.apps" :shared="sharedComputer" :on-start-radio="onStartRadio" @changed="emit('changed')" @log="emit('log')" />
          <NetworkLinks v-if="personal" class="mt-3" :network="personal" label="Your personal network" :networks="all" :links="links?.links" :asks="links?.asks" :linking="linking" :error="links?.linksError ?? null" :shared-computer="sharedComputer" />
        </template>
      </div>
    </div>
  </template>
</template>
