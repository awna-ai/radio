<script setup lang="ts">
import { computed } from 'vue'
import { apart, countWords, noPostWords, type Network } from '../networks'
import { inQuotes } from '../quotes'
import type { NetworkDetail } from './useNetworks'
import NetworkLinks from './NetworkLinks.vue'
import NetworkPeople from './NetworkPeople.vue'
import ParticipantBadges from './ParticipantBadges.vue'
import ScopeBadge from './ScopeBadge.vue'
import WorksTogether from './WorksTogether.vue'
const props = defineProps<{ network: Network; label: string; networks: Network[]; detail?: NetworkDetail; /** Whether this computer is a shared one. */ sharedComputer: boolean }>()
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
          <div class="form-label">How you treat this network</div>
          <div><ScopeBadge :scope="network.scope" /></div>
          <div v-if="heardOf && sharedComputer" class="form-hint">On this computer only. A network that a shared computer joins starts as internal, unless it was marked external there before, and only its own command line changes that.</div>
          <div v-else-if="heardOf" class="form-hint">Your choice, on this computer only. A network you join counts as external until you say in Radio's own alert that it is internal.</div>
        </div>
        <div v-if="!heardOf" class="mb-3">This screen doesn't know this kind of network, so it can't say how it connects or what it may link with.</div>
        <div v-else class="mb-3">
          <div class="form-label">Connection</div>
          <div>{{ network.direct ? 'Direct allowed' : 'Relay only' }}</div>
          <div v-if="network.direct" class="form-hint">Computers in <bdi>{{ label }}</bdi> may connect to this one directly. That is faster, but the others learn this computer's address, and so does the network's relay.</div>
          <div v-else class="form-hint">Everything goes through the network's relay. It sees this computer's address, and which computers talk, when and how much, never what they say. The other computers don't learn that address, unless one of them runs the relay.</div>
        </div>
        <div>
          <div class="form-label">How you appear</div>
          <div v-if="own" class="d-flex flex-wrap gap-2 align-items-center">
            <bdi v-if="own.name !== undefined" class="fw-bold text-break">{{ inQuotes(own.name) }}</bdi><span v-else>This computer has no name in <bdi>{{ label }}</bdi>, so the others see its fingerprint alone.</span>
            <ParticipantBadges :participant="own" />
          </div>
          <div v-else-if="detail?.people && detail.more" class="text-secondary">This computer isn't among the first {{ detail.people.length.toLocaleString('en') }}, which are all this screen reads.</div>
          <div v-else-if="detail?.people" class="text-secondary">Radio doesn't say how this computer appears there.</div>
          <div class="form-hint">This network has a key of its own for this computer, which no other network of yours uses.</div>
        </div>
      </div>
    </div>
    <template v-if="network.state === 'member' && network.scope !== 'personal'">
      <div class="row row-cards mb-3">
        <div v-if="heardOf" class="col-12 col-md-6"><div class="card h-100">
          <div class="card-header"><h3 class="card-title">Work together</h3></div>
          <div class="card-body text-secondary small">
            <template v-if="network.worksTogether">On. Everyone in <bdi>{{ label }}</bdi> turned it on, so it works like your own computers: apps may send files and messages to each other and run work on each other's computers.</template>
            <template v-else-if="network.scope === 'internal'">Off. It turns on only when everyone in <bdi>{{ label }}</bdi> turns it on. Then apps may send files and messages to each other and run work on each other's computers.</template>
            <template v-else>Off. An external network never works together.</template>
          </div>
        </div></div>
        <div class="col-12 col-md-6"><NetworkLinks class="h-100" :network="network" :label="label" :networks="networks" :links="detail?.links" :error="detail?.linksError ?? null" :shared-computer="sharedComputer" /></div>
      </div>
      <NetworkPeople :people="detail?.people" :more="detail?.more ?? false" :error="detail?.peopleError ?? null" />
    </template>
  </div>
</template>
