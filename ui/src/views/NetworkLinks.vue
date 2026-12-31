<script setup lang="ts">
import { IconFingerprint, IconLink } from '@tabler/icons-vue'
import { linkWords, networkLabel, type Network, type NetworkLink } from '../networks'
import { inQuotes } from '../quotes'
const props = defineProps<{ network: Network; label: string; networks: Network[]; links?: NetworkLink[]; error: string | null; /** Whether this computer is a shared one. */ sharedComputer: boolean }>()
/** A network this computer is in, by the name the person knows it by. Only for a link that counts: any other may carry the id of a network that isn't that one, and so may one with a network this computer left. */
function known(link: NetworkLink): string | null {
  return link.counts && props.networks.some(network => network.id === link.network && network.state === 'member') ? networkLabel(link.network!, props.networks) : null
}
function other(link: NetworkLink): string {
  if (link.network === undefined) return "a network Radio doesn't know yet"
  return `${link.name === undefined ? 'a network with no name' : inQuotes(link.name)} (${link.network.slice(0, 8)})`
}
</script>

<template>
  <div class="card">
    <div class="card-header"><h3 class="card-title">Linked networks</h3></div>
    <div v-if="error" class="alert alert-danger m-3" role="alert">Links can't be shown: {{ error }}</div>
    <div v-if="links?.length" class="list-group list-group-flush">
      <div v-for="link in links" :key="link.entry" class="list-group-item">
        <div class="text-break"><bdi>{{ known(link) ?? other(link) }}</bdi></div>
        <div class="d-flex flex-wrap gap-1 mt-1">
          <span v-if="link.founder !== undefined" class="badge bg-secondary-lt font-monospace text-wrap" title="Its founder's key fingerprint"><IconFingerprint class="icon me-1" />{{ link.founder.slice(0, 16) }}</span>
          <span v-if="link.counts" class="badge bg-indigo-lt"><IconLink class="icon me-1" />linked</span>
        </div>
        <div v-if="!link.counts" class="text-secondary small mt-1">{{ linkWords(link) }}</div>
      </div>
    </div>
    <div v-else-if="links" class="card-body text-secondary small">
      None.
      <template v-if="sharedComputer">A shared computer never links networks.</template>
      <template v-else-if="network.scope === 'personal'"><bdi>{{ label }}</bdi> can link with an internal network when both founders agree. It can never link with an external one.</template>
      <template v-else-if="network.scope === 'internal'"><bdi>{{ label }}</bdi> can link with your personal network or another internal one when both founders agree. It can never link with an external one.</template>
      <template v-else-if="network.scope === 'external'"><bdi>{{ label }}</bdi> can link with another external network when both founders agree. It can never link with your personal network or an internal one.</template>
    </div>
    <div v-else-if="!error" class="card-body text-secondary">Loading links…</div>
  </div>
</template>
