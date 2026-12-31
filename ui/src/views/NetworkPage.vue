<script setup lang="ts">
import { computed } from 'vue'
import { noPostWords, peopleMost, type Network } from '../networks'
import { inQuotes } from '../quotes'
import type { NetworkDetail } from './useNetworks'
import NetworkLinks from './NetworkLinks.vue'
import NetworkPeople from './NetworkPeople.vue'
import ParticipantBadges from './ParticipantBadges.vue'
import ScopeBadge from './ScopeBadge.vue'
import WorksTogether from './WorksTogether.vue'
const props = defineProps<{ network: Network; label: string; networks: Network[]; detail?: NetworkDetail }>()
const own = computed(() => props.detail?.people?.find(person => person.own)?.participant)
const count = computed(() => {
  const people = props.detail?.people
  if (!people) return null
  return props.detail?.more ? `more than ${peopleMost.toLocaleString('en')} computers` : `${people.length} ${people.length === 1 ? 'computer' : 'computers'}`
})
const gone = computed(() => ['left', 'removed'].includes(props.network.state) ? noPostWords({ ...props.network, name: props.label })
  : `This computer isn't a member of ${props.label} now.`)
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
          <div class="form-label">How you treat this network</div>
          <div><ScopeBadge :scope="network.scope" /></div>
          <div class="form-hint">Your choice, on this computer only. A network you join counts as external until you say in Radio's own alert that it is internal.</div>
        </div>
        <div class="mb-3">
          <div class="form-label">Connection</div>
          <div>{{ network.direct ? 'Direct allowed' : 'Relay only' }}</div>
          <div v-if="network.direct" class="form-hint">Computers in <bdi>{{ label }}</bdi> may connect to this one directly. That is faster, but the others learn this computer's address.</div>
          <div v-else class="form-hint">Everything goes through the network's relay, which sees which computers talk and when, never what they say.</div>
        </div>
        <div>
          <div class="form-label">How you appear</div>
          <div v-if="own" class="d-flex flex-wrap gap-2 align-items-center">
            <bdi v-if="own.name !== undefined" class="fw-bold text-break">{{ inQuotes(own.name) }}</bdi><span v-else>This computer has no name in <bdi>{{ label }}</bdi>, so the others see its fingerprint alone.</span>
            <ParticipantBadges :participant="own" />
          </div>
          <div v-else-if="detail?.people" class="text-secondary">Radio doesn't say how this computer appears there.</div>
          <div class="form-hint">This network has a key of its own for this computer, which no other network of yours uses.</div>
        </div>
      </div>
    </div>
    <template v-if="network.state === 'member' && network.scope !== 'personal'">
      <div class="row row-cards mb-3">
        <div class="col-12 col-md-6"><div class="card h-100">
          <div class="card-header"><h3 class="card-title">Work together</h3></div>
          <div class="card-body text-secondary small">
            <template v-if="network.worksTogether">On. Everyone in <bdi>{{ label }}</bdi> turned it on, so it works like your own computers: apps may send files and messages to each other and run work on each other's computers.</template>
            <template v-else-if="network.scope === 'internal'">Off. It turns on only when everyone in <bdi>{{ label }}</bdi> turns it on. Then apps may send files and messages to each other and run work on each other's computers.</template>
            <template v-else>Off. An external network never works together.</template>
          </div>
        </div></div>
        <div class="col-12 col-md-6"><NetworkLinks class="h-100" :network="network" :label="label" :networks="networks" :links="detail?.links" :error="detail?.linksError ?? null" /></div>
      </div>
      <NetworkPeople :people="detail?.people" :more="detail?.more ?? false" :error="detail?.peopleError ?? null" />
    </template>
  </div>
</template>
