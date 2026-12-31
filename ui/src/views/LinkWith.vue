<script setup lang="ts">
import { computed, ref, watch } from 'vue'
import { IconLink } from '@tabler/icons-vue'
import { linkable } from '../linking'
import { networkLabel, type LinkAsk, type Network, type NetworkLink } from '../networks'
import type { Linking } from './useLinking'
import LinkNote from './LinkNote.vue'
/** Asks another network this computer is in to link with this one. */
const props = defineProps<{ network: Network; label: string; networks: Network[]; /** Not there while they are read again, and the choice stays meanwhile. */ links?: NetworkLink[]; asks?: LinkAsk[]; linking: Linking }>()
const open = ref(false)
const picked = ref<string | null>(null)
const options = computed(() => props.links && props.asks ? linkable(props.network, props.networks, props.links, props.asks) : null)
const step = computed(() => picked.value === null ? null : { kind: 'ask', other: picked.value } as const)
const state = computed(() => step.value === null ? undefined : props.linking.of(props.network.id, step.value))
// Once it is asked, or can't be any more, it stands with the asks or not at all.
watch(options, fresh => {
  if (picked.value === null || !fresh || fresh.some(option => option.fits && option.network.id === picked.value)) return
  picked.value = null; open.value = false
})
function ask(): void { if (step.value) void props.linking.take(props.network.id, props.label, step.value) }
</script>

<template>
  <div v-if="options" class="card-footer">
    <button v-if="!open" type="button" class="btn btn-sm" @click="open = true"><IconLink class="icon me-1" />Link with another network…</button>
    <div v-else>
      <div class="form-label">Link <bdi>{{ label }}</bdi> with</div>
      <label v-for="{ network: other, fits } in options" :key="other.id" class="form-check">
        <input v-model="picked" class="form-check-input" type="radio" name="link-with" :value="other.id" :disabled="!fits || state?.busy || state?.asked">
        <span class="form-check-label text-break"><bdi>{{ networkLabel(other.id, networks) }}</bdi> ({{ other.scope }}){{ fits ? '' : ': a private and an external network never link' }}</span>
      </label>
      <div v-if="!options.some(option => option.fits)" class="text-secondary small mb-2">This computer is in no other network that <bdi>{{ label }}</bdi> can link with. Only a computer that is in both can ask.</div>
      <div class="form-hint mb-2">Only the founder of <bdi>{{ label }}</bdi> can ask, on the founder's own computer, and the other network's founder has to agree, unless they did before and never unlinked.</div>
      <div class="btn-list">
        <button type="button" class="btn btn-sm btn-primary" :disabled="step === null || state?.busy || state?.asked" @click="ask">Ask to link</button>
        <button type="button" class="btn btn-sm" @click="open = false">Close</button>
      </div>
      <LinkNote :state="state" :on-close="() => { if (step) linking.close(network.id, step) }" />
    </div>
  </div>
</template>
