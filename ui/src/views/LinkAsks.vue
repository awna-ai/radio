<script setup lang="ts">
import { IconFingerprint } from '@tabler/icons-vue'
import { linkWords, networkLabel, type LinkAsk, type Network } from '../networks'
import { inQuotes } from '../quotes'
import type { Linking } from './useLinking'
import LinkMark from './LinkMark.vue'
import LinkNote from './LinkNote.vue'
/** The asks to link that wait: those for the person here to answer, then those this computer made. */
const props = defineProps<{ network: Network; label: string; networks: Network[]; asks: LinkAsk[]; linking: Linking }>()
const isMember = (id: string) => props.networks.some(network => network.id === id && network.state === 'member')
/** Of an ask from outside, never the name the person knows a network by: anybody can write its id into one. */
const theirs = (ask: LinkAsk) => `${ask.name === undefined ? 'A network with no name' : inQuotes(ask.name)} (${ask.network.slice(0, 8)})`
const agree = (ask: LinkAsk) => ({ kind: 'agree', computer: ask.computer, entry: ask.entry } as const)
const decline = (ask: LinkAsk) => ({ kind: 'decline', computer: ask.computer, entry: ask.entry } as const)
const again = (ask: LinkAsk) => ({ kind: 'ask', other: ask.network } as const)
const cancel = (ask: LinkAsk) => ({ kind: 'cancel', to: ask.to } as const)
function arrived(ask: LinkAsk): string {
  if (ask.delivered === true) return "Their computer has the ask. If they decline, Radio doesn't tell you."
  if (ask.delivered === false) return "Their computer refused the ask, and Radio doesn't send it again."
  return "Radio doesn't know yet whether the ask arrived. It tries about every ten minutes until it does, but once Radio was restarted, only after you ask again."
}
</script>

<template>
  <div class="list-group list-group-flush">
    <div v-for="ask in asks.filter(ask => !ask.own)" :key="`${ask.computer} ${ask.entry}`" class="list-group-item">
      <div class="text-break"><bdi>{{ theirs(ask) }}</bdi> asks to link with <bdi>{{ label }}</bdi>.</div>
      <div v-if="ask.founder !== undefined" class="mt-1"><span class="badge bg-secondary-lt font-monospace text-wrap" title="Its founder's key fingerprint"><IconFingerprint class="icon me-1" />{{ ask.founder.slice(0, 16) }}</span></div>
      <div class="text-secondary small mt-2">If you agree, everyone in that network learns the name, the founder and the relays of <bdi>{{ label }}</bdi>. Then a room can be opened as shared by the two, and whoever is in it reads what both sides write there. The other rooms of <bdi>{{ label }}</bdi> stay its own, and the link lets no app of theirs run work on its computers.</div>
      <div v-if="ask.whyNot !== undefined" class="text-secondary small mt-2">A link {{ linkWords(ask) }}.</div>
      <LinkMark v-if="ask.whyNot !== undefined && ask.whyNot !== 'shared' && !isMember(ask.network)" :network="network" :label="label" :entry="ask.entry" :why-not="ask.whyNot" :linking="linking" />
      <div class="btn-list mt-2">
        <button v-if="ask.whyNot === undefined" type="button" class="btn btn-sm btn-primary" :disabled="linking.of(network.id, agree(ask))?.busy || linking.of(network.id, agree(ask))?.asked" @click="linking.take(network.id, label, agree(ask))">Agree to link</button>
        <button type="button" class="btn btn-sm" title="Radio doesn't tell the one who asked" :disabled="linking.of(network.id, decline(ask))?.busy" @click="linking.take(network.id, label, decline(ask))">Decline</button>
      </div>
      <LinkNote :state="linking.of(network.id, agree(ask))" :on-close="() => linking.close(network.id, agree(ask))" />
      <LinkNote :state="linking.of(network.id, decline(ask))" :on-close="() => linking.close(network.id, decline(ask))" />
    </div>
    <div v-for="ask in asks.filter(ask => ask.own)" :key="`own ${ask.network}`" class="list-group-item">
      <div class="text-break">Waiting for the founder of <bdi>{{ networkLabel(ask.network, networks) }}</bdi> to agree</div>
      <div class="text-secondary small mt-1">{{ ask.whyNot === undefined ? arrived(ask) : `A link ${linkWords(ask)}.` }}</div>
      <div class="btn-list mt-2">
        <button v-if="ask.whyNot === undefined" type="button" class="btn btn-sm" :disabled="linking.of(network.id, again(ask))?.busy || linking.of(network.id, again(ask))?.asked" @click="linking.take(network.id, label, again(ask))">Ask again</button>
        <button type="button" class="btn btn-sm" :disabled="linking.of(network.id, cancel(ask))?.busy" @click="linking.take(network.id, label, cancel(ask))">Cancel the ask</button>
      </div>
      <LinkNote :state="linking.of(network.id, again(ask))" :on-close="() => linking.close(network.id, again(ask))" />
      <LinkNote :state="linking.of(network.id, cancel(ask))" :on-close="() => linking.close(network.id, cancel(ask))" />
    </div>
  </div>
</template>
