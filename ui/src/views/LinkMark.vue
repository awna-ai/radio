<script setup lang="ts">
import { computed } from 'vue'
import { kindOf } from '../linking'
import type { Network } from '../networks'
import type { Linking } from './useLinking'
import LinkNote from './LinkNote.vue'
/** How the person treats a network this computer isn't in, for a link or an ask that names it. */
const props = defineProps<{ network: Network; label: string; entry: string; whyNot: string; linking: Linking }>()
type Scope = 'internal' | 'external'
/** The mark with which the two may link. */
const same = computed<Scope>(() => kindOf(props.network.scope) === 'external' ? 'external' : 'internal')
/** Marked the other way already, there is only the one to change to. */
const offered = computed<Scope[]>(() => props.whyNot === 'other_scope' ? [same.value] : [same.value, same.value === 'internal' ? 'external' : 'internal'])
const step = (scope: Scope) => ({ kind: 'mark', entry: props.entry, scope } as const)
const state = computed(() => props.linking.of(props.network.id, step(same.value)))
</script>

<template>
  <div class="mt-2">
    <div class="small">This computer isn't in that network, so you say how you treat it. Compare the fingerprint above with its founder first, outside Radio: anybody can give a network any name.<template v-if="whyNot === 'no_mark'"> If you never said whether <bdi>{{ label }}</bdi> itself is internal or external, that comes first.</template></div>
    <div class="btn-list mt-2">
      <button v-for="scope in offered" :key="scope" type="button" class="btn btn-sm" :disabled="state?.busy || state?.asked" @click="linking.take(network.id, label, step(scope))">It is {{ scope }}</button>
    </div>
    <LinkNote :state="state" :on-close="() => linking.close(network.id, step(same))" />
  </div>
</template>
