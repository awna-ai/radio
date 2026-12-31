<script setup lang="ts">
import { ref } from 'vue'
import { IconFingerprint, IconLink } from '@tabler/icons-vue'
import { kindOf } from '../linking'
import { linkWords, networkLabel, type LinkAsk, type Network, type NetworkLink } from '../networks'
import { inQuotes } from '../quotes'
import type { Linking } from './useLinking'
import LinkAsks from './LinkAsks.vue'
import LinkMark from './LinkMark.vue'
import LinkNote from './LinkNote.vue'
import LinkWith from './LinkWith.vue'
const props = defineProps<{ network: Network; label: string; networks: Network[]; links?: NetworkLink[]; asks?: LinkAsk[]; linking: Linking; error: string | null; /** Whether this computer is a shared one. */ sharedComputer: boolean }>()
/** A network this computer is in, by the name the person knows it by. Only for a link that counts: any other may carry the id of a network that isn't that one, and so may one with a network this computer left. */
function known(link: NetworkLink): string | null {
  return link.counts && props.networks.some(network => network.id === link.network && network.state === 'member') ? networkLabel(link.network!, props.networks) : null
}
function other(link: NetworkLink): string {
  if (link.network === undefined) return "a network Radio doesn't know yet"
  return `${link.name === undefined ? 'a network with no name' : inQuotes(link.name)} (${link.network.slice(0, 8)})`
}
const isMember = (id: string) => props.networks.some(network => network.id === id && network.state === 'member')
/** The link the person is about to end. */
const ending = ref<string | null>(null)
const unlink = (link: NetworkLink) => ({ kind: 'unlink', entry: link.entry } as const)
async function end(link: NetworkLink): Promise<void> {
  ending.value = null
  await props.linking.take(props.network.id, props.label, unlink(link))
}
</script>

<template>
  <div class="card">
    <div class="card-header"><h3 class="card-title">Linked networks</h3></div>
    <div v-if="error" class="alert alert-danger m-3" role="alert">Links can't be shown: {{ error }}</div>
    <LinkAsks v-if="asks?.length" :network="network" :label="label" :networks="networks" :asks="asks" :linking="linking" />
    <div v-if="links?.length" class="list-group list-group-flush">
      <div v-for="link in links" :key="link.entry" class="list-group-item">
        <div class="text-break"><bdi>{{ known(link) ?? other(link) }}</bdi></div>
        <div class="d-flex flex-wrap gap-1 mt-1">
          <span v-if="link.founder !== undefined" class="badge bg-secondary-lt font-monospace text-wrap" title="Its founder's key fingerprint"><IconFingerprint class="icon me-1" />{{ link.founder.slice(0, 16) }}</span>
          <span v-if="link.counts" class="badge bg-indigo-lt"><IconLink class="icon me-1" />linked</span>
        </div>
        <div v-if="!link.counts" class="text-secondary small mt-1">{{ linkWords(link) }}</div>
        <LinkMark v-if="link.network !== undefined && link.agreed && (link.whyNot === 'no_mark' || link.whyNot === 'other_scope') && !isMember(link.network)" :network="network" :label="label" :entry="link.entry" :why-not="link.whyNot" :linking="linking" />
        <div v-if="ending === link.entry" class="mt-2">
          <div class="small"><template v-if="link.agreed">This ends the link for everyone in both networks, as soon as their computers hear of it. Rooms the two share stay, read only.</template><template v-else>This takes back the yes of <bdi>{{ label }}</bdi>, for everyone in it. If the link still stood, it ends.</template> Only the founder of <bdi>{{ label }}</bdi> can do this, on the founder's own computer.</div>
          <div class="btn-list mt-2"><button type="button" class="btn btn-sm btn-danger" @click="end(link)">{{ link.agreed ? 'Unlink for everyone' : 'Take the yes back' }}</button><button type="button" class="btn btn-sm" @click="ending = null">Keep the link</button></div>
        </div>
        <div v-else class="mt-2"><button type="button" class="btn btn-sm" :disabled="linking.of(network.id, unlink(link))?.busy" @click="ending = link.entry">Unlink</button></div>
        <LinkNote :state="linking.of(network.id, unlink(link))" :on-close="() => linking.close(network.id, unlink(link))" />
      </div>
    </div>
    <div v-else-if="links && !asks?.length" class="card-body text-secondary small">
      None.
      <template v-if="sharedComputer">A shared computer never links networks.</template>
      <template v-else-if="network.scope === 'personal'"><bdi>{{ label }}</bdi> can link with an internal network when both founders agree. It can never link with an external one.</template>
      <template v-else-if="network.scope === 'internal'"><bdi>{{ label }}</bdi> can link with your personal network or another internal one when both founders agree. It can never link with an external one.</template>
      <template v-else-if="network.scope === 'external'"><bdi>{{ label }}</bdi> can link with another external network when both founders agree. It can never link with your personal network or an internal one.</template>
    </div>
    <div v-else-if="!error" class="card-body text-secondary">Loading links…</div>
    <LinkWith v-if="links && asks && !sharedComputer && kindOf(network.scope) !== null" :network="network" :label="label" :networks="networks" :links="links" :asks="asks" :linking="linking" />
  </div>
</template>
