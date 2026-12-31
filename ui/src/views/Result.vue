<script setup lang="ts">
import { computed, onUnmounted, ref } from 'vue'
import { IconArrowBackUp, IconCopy } from '@tabler/icons-vue'
import type { PanelState } from '../rooms'
import type { PanelResult } from '../results'
import { panelOpen, outcomeWords } from '../panels'
const props = defineProps<{ panel: PanelState; result: PanelResult | null; /** Whether it can go into another room as a quote. */ quotable?: boolean }>()
const emit = defineEmits<{ bring: [] }>()
const live = computed(() => panelOpen(props.panel))
const agreed = computed(() => props.panel.outcome === 'agreed')
const heading = computed(() => !props.result || live.value ? 'So far' : props.panel.outcome === 'open' ? outcomeWords(props.panel) : props.panel.outcome === 'agreed' ? 'Agreed' : props.panel.outcome === 'deadlock' ? 'No agreement' : props.panel.outcome)
const answer = computed(() => agreed.value ? props.result?.answer : props.result?.groups[0]?.answer)
const count = computed(() => props.result?.groups[0]?.members.length ?? 0)
const copied = ref('Copy as text')
let timer: ReturnType<typeof setTimeout> | undefined
let stopped = false
async function copy(): Promise<void> {
  let label: string
  try { await navigator.clipboard.writeText(props.result!.markdown); label = 'Copied' }
  catch { label = 'Copy failed' }
  if (stopped) return
  copied.value = label
  clearTimeout(timer)
  timer = setTimeout(() => { copied.value = 'Copy as text' }, 2000)
}
onUnmounted(() => { stopped = true; clearTimeout(timer) })
</script>

<template>
  <div class="card">
    <div v-if="result && !live" class="card-status-top" :class="agreed ? 'bg-green' : panel.outcome === 'deadlock' ? 'bg-orange' : 'bg-secondary'" />
    <div class="card-header"><h3 class="card-title">{{ heading }}</h3><div v-if="quotable && result" class="card-actions"><button type="button" class="btn btn-sm" @click="emit('bring')"><IconArrowBackUp class="icon me-1" />Bring back…</button></div></div>
    <div class="card-body">
      <p v-if="!result" class="text-secondary mb-0">{{ panel.round ? "The result can't be shown." : 'No round has finished yet.' }}</p>
      <template v-else>
        <div v-if="live" class="mb-2"><span class="badge bg-green-lt">{{ count }} of {{ panel.seats.length }} agree</span></div>
        <p v-else-if="agreed" class="text-secondary">A proposal for you, not a decision.</p>
        <p v-else-if="panel.outcome === 'deadlock'" class="text-secondary">The seats stopped moving closer after round {{ result.rounds }}. The largest group's answer, as a proposal:</p>
        <p v-else-if="panel.outcome === 'open' && panel.expired" class="text-secondary">The time box ran out after round {{ result.rounds }}. The newest round's proposal:</p>
        <ol v-if="Array.isArray(answer) && answer.length" class="mb-2"><li v-for="(item, index) in answer" :key="index">{{ item }}</li></ol>
        <p v-else-if="typeof answer === 'string' && answer" class="mb-2">{{ answer }}</p>
        <p v-else class="mb-2 text-secondary">None</p>
        <div v-if="live" class="text-secondary small">A proposal for you, not a decision. You choose what happens next.</div>
        <div v-else-if="agreed" class="text-secondary small mb-3">{{ count === panel.seats.length ? `All ${panel.seats.length}` : `${count} of ${panel.seats.length}` }} seats agreed in round {{ result.rounds }}.</div>
        <template v-if="!live && result.dissent.length">
          <div class="subheader mt-2 mb-1">Dissent</div>
          <ul class="list-unstyled small"><li v-for="(entry, index) in result.dissent" :key="index">{{ entry.member }}{{ entry.holdout ? ' (holdout)' : '' }}{{ entry.objections ? `: ${entry.objections}` : '' }}</li></ul>
        </template>
        <button v-if="!live" type="button" class="btn" @click="copy"><IconCopy class="icon me-1" />{{ copied }}</button>
      </template>
    </div>
  </div>
</template>
