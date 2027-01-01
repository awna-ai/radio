<script setup lang="ts">
import { computed } from 'vue'
import { apart, countWords, noPostWords, type Network } from '../networks'
import { inQuotes } from '../quotes'
import type { Marks } from './useMarks'
import type { Linking } from './useLinking'
import type { NetworkDetail } from './useNetworks'
import type { Relays } from './useRelays'
import AppearAs from './AppearAs.vue'
import DirectConnection from './DirectConnection.vue'
import LeaveNetwork from './LeaveNetwork.vue'
import NetworkLinks from './NetworkLinks.vue'
import NetworkPeople from './NetworkPeople.vue'
import NetworkRelays from './NetworkRelays.vue'
import ParticipantBadges from './ParticipantBadges.vue'
import ScopeBadge from './ScopeBadge.vue'
import TreatAs from './TreatAs.vue'
import WorkTogether from './WorkTogether.vue'
import WorksTogether from './WorksTogether.vue'
const props = defineProps<{ network: Network; label: string; networks: Network[]; detail?: NetworkDetail; marks: Marks; linking: Linking; relays: Relays; /** Whether this computer is a shared one. */ sharedComputer: boolean }>()
const emit = defineEmits<{ /** Who is in it, or who vouches for whom, changed or may have. */ people: [] }>()
const own = computed(() => props.detail?.people?.find(person => person.own)?.participant)
const count = computed(() => props.detail?.people ? countWords(props.detail.people.length, props.detail.more) : null)
/** Whether this screen knows what a network of this scope does. A later Radio may add one. */
const heardOf = computed(() => ['internal', 'external'].includes(props.network.scope))
const gone = computed(() => ['left', 'removed'].includes(props.network.state) ? noPostWords({ ...props.network, name: props.label })
  : `This computer isn't a member of ${apart(props.label)} now.`)
</script>

<template>
  <div class="network-page">
    <div class="card mb-3">
      <div class="card-header"><div>
        <h3 class="card-title d-flex flex-wrap align-items-center gap-2"><bdi>{{ label }}</bdi><ScopeBadge :scope="network.scope" /><WorksTogether v-if="network.worksTogether" /></h3>
        <div v-if="network.state === 'member' && count" class="text-secondary small">{{ count }}</div>
      </div></div>
      <div v-if="network.state !== 'member'" class="card-body text-secondary">{{ gone }}</div>
      <div v-else-if="network.scope === 'personal'" class="card-body text-secondary">This shared computer is in this personal network too, and keeps it apart from the others. Radio doesn't list the computers of this personal network here: open Radio on one of them to see them.</div>
      <div v-else class="card-body">
        <div v-if="network.full" class="alert alert-warning" role="alert">The rooms of <bdi>{{ label }}</bdi> take all the space they may on this computer, so Radio stores nothing new from them.</div>
        <div class="mb-3">
          <TreatAs :network="network" :label="label" :marks="marks" :fixed="sharedComputer || !heardOf" />
          <div v-if="heardOf && sharedComputer" class="form-hint">On this computer only. A network that a shared computer joins starts as internal, unless it was marked external there before, and only its own command line changes that.</div>
          <div v-else-if="heardOf" class="form-hint">Your choice, on this computer only. A network you join counts as external until you say in Radio's own alert that it is internal.
            <template v-if="network.scope === 'external'">Its links count only once you have said which it is, so choose External to keep it so.</template>
            <template v-else>Marking it external also turns off direct connections and this computer's Work together there.</template></div>
        </div>
        <div v-if="!heardOf" class="mb-3">This screen doesn't know this kind of network, so it can't say how it connects or what it may link with.</div>
        <div v-else class="mb-3"><DirectConnection :network="network" :label="label" :networks="networks" :marks="marks" :shared-computer="sharedComputer" /></div>
        <div>
          <div class="form-label">How you appear</div>
          <div v-if="own" class="d-flex flex-wrap gap-2 align-items-center">
            <bdi v-if="own.name !== undefined" class="fw-bold text-break">{{ inQuotes(own.name) }}</bdi><span v-else>This computer has no name in <bdi>{{ label }}</bdi>, so the others see its fingerprint alone.</span>
            <ParticipantBadges :participant="own" />
          </div>
          <div v-else-if="detail?.people && detail.more" class="text-secondary">This computer isn't among the first {{ detail.people.length.toLocaleString('en') }}, which are all this screen reads.</div>
          <div v-else-if="detail?.people" class="text-secondary">Radio doesn't say how this computer appears there.</div>
          <AppearAs v-if="own" :network="network" :label="label" :own="own" :marks="marks" :shared-computer="sharedComputer" />
          <div class="form-hint">This network has a key of its own for this computer, which no other network of yours uses.</div>
        </div>
      </div>
    </div>
    <template v-if="network.state === 'member' && network.scope !== 'personal'">
      <div class="row row-cards mb-3">
        <div v-if="heardOf" class="col-12 col-md-6"><WorkTogether class="h-100" :network="network" :label="label" :marks="marks" :shared-computer="sharedComputer" /></div>
        <div class="col-12 col-md-6"><NetworkLinks class="h-100" :network="network" :label="label" :networks="networks" :links="detail?.links" :asks="detail?.asks" :linking="linking" :error="detail?.linksError ?? null" :shared-computer="sharedComputer" /></div>
      </div>
      <NetworkRelays v-if="heardOf" :label="label" :relays="relays" :shared-computer="sharedComputer" />
      <NetworkPeople :network="network" :label="label" :people="detail?.people" :more="detail?.more ?? false" :error="detail?.peopleError ?? null" @changed="emit('people')" />
    </template>
    <LeaveNetwork v-if="network.scope !== 'personal' && ['member', 'left', 'removed'].includes(network.state)" :network="network" :label="label" :marks="marks" :shared-computer="sharedComputer" />
  </div>
</template>
