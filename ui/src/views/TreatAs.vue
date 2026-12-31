<script setup lang="ts">
import { computed } from 'vue'
import { IconBuilding, IconWorld } from '@tabler/icons-vue'
import type { Network } from '../networks'
import type { Marks } from './useMarks'
import MarkNote from './MarkNote.vue'
import ScopeBadge from './ScopeBadge.vue'
const props = defineProps<{ network: Network; label: string; marks: Marks; /** Whether this computer is a shared one, or its scope is one this screen doesn't know. */ fixed: boolean }>()
const choices = [{ scope: 'internal', says: 'Internal', icon: IconBuilding }, { scope: 'external', says: 'External', icon: IconWorld }] as const
const state = computed(() => props.marks.of(props.network.id, 'scope'))
function choose(scope: 'internal' | 'external'): void {
  // An external network may only be Radio's choice so far, and nothing says which: asking again makes it the person's.
  if (scope === 'internal' && props.network.scope === scope) return
  void props.marks.ask(props.network, props.label, { kind: 'scope', scope })
}
</script>

<template>
  <div class="form-label">How you treat this network</div>
  <div v-if="fixed"><ScopeBadge :scope="network.scope" /></div>
  <template v-else>
    <div class="btn-list" role="group" aria-label="How you treat this network">
      <button v-for="choice in choices" :key="choice.scope" type="button" class="btn" :class="{ 'btn-outline-primary active': network.scope === choice.scope }"
              :aria-pressed="network.scope === choice.scope" :disabled="state.busy" @click="choose(choice.scope)"><component :is="choice.icon" class="icon me-1" />{{ choice.says }}</button>
    </div>
    <MarkNote :state="state" :on-close="() => marks.close(network.id, 'scope')">{{ state.shows ? `It stays ${network.scope === 'internal' ? 'Internal' : 'External'} until you choose Change there.` : 'It counts as external either way, and its links can count once you choose Change there.' }}</MarkNote>
  </template>
</template>
