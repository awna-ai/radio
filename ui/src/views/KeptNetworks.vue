<script setup lang="ts">
import { IconTrash } from '@tabler/icons-vue'
import { keptMost, type Kept } from '../standing'
import { radioTransport } from '../transport'
import AskedNote from './AskedNote.vue'
import { useKept } from './useKept'
/** What stays of networks that are in no list any more: a personal one that was left, and one deleted while it was marked external. */
const props = defineProps<{ /** Changes with the networks Radio lists; null until it listed them. */ listed: string | null; /** Whether this computer is a shared one. */ sharedComputer: boolean }>()
const { kept, error, asked, busy, refused, ask, close } = useKept(radioTransport.useBackend(), () => props.listed)
function says({ rooms, keys, external }: Kept): string {
  return [`${rooms.toLocaleString('en')} ${rooms === 1 ? 'room' : 'rooms'}`, ...(keys ? ['A personal network of yours, with its keys'] : []), ...(external ? ['Marked external'] : [])].join(' · ')
}
</script>

<template>
  <div v-if="kept.length || error?.kind === 'refused' || error?.kind === 'unreadable'" class="card mt-3 kept-networks">
    <div class="card-header"><h3 class="card-title">Kept from networks that are gone</h3></div>
    <div v-if="error" class="card-body text-secondary small">What this computer keeps of them can't be shown: {{ error.message }}</div>
    <template v-if="kept.length">
      <div class="card-body text-secondary small">Radio keeps a personal network's rooms and keys once this computer is out of it, and remembers a network you deleted while it was external. Either can keep you out of a network that is really yours. {{ sharedComputer ? 'A shared computer deletes them only at its own command line.' : 'Delete one if you want to join it afresh.' }}</div>
      <div class="list-group list-group-flush">
        <div v-for="item in kept" :key="item.network" class="list-group-item">
          <div class="d-flex flex-wrap gap-2 align-items-center">
            <div class="flex-fill">
              <div>Network <span class="font-monospace" :title="item.network">{{ item.network.slice(0, 8) }}</span></div>
              <div class="text-secondary small">{{ says(item) }}</div>
            </div>
            <button v-if="!sharedComputer" type="button" class="btn btn-sm" :disabled="busy !== null" :aria-label="`Delete what is kept of network ${item.network.slice(0, 8)}…`" @click="ask(item.network)"><IconTrash class="icon me-1" />Delete…</button>
          </div>
          <AskedNote v-if="asked.has(item.network)" :on-close="() => close(item.network)">Nothing is deleted until you choose Delete there.</AskedNote>
          <div v-if="refused?.network === item.network" class="invalid-feedback d-block text-break" role="alert">{{ refused.words }}</div>
        </div>
      </div>
      <div v-if="kept.length >= keptMost" class="card-footer text-secondary small">Only the first {{ keptMost }} are listed.</div>
    </template>
  </div>
</template>
