<script setup lang="ts">
import { IconCircleCheck, IconHourglass } from '@tabler/icons-vue'
import type { PanelState, Member } from '../rooms'
import { sameMember, panelOpen } from '../panels'
import { authorInitial, authorName, authorTone } from '../people'
import { useRadioWords } from '../words'
const props = defineProps<{ panel: PanelState }>()
const words = useRadioWords()
function posted(seat: Member): boolean { return props.panel.posted.some(member => sameMember(member, seat)) }
function timeBox(value: string): string { return value === '15m' ? '15 minutes' : value === '1h' ? '1 hour' : value === 'deadlock' ? 'until it ends' : value }
</script>

<template>
  <div class="card mb-3">
    <div class="card-header"><h3 class="card-title">Seats</h3><div v-if="panelOpen(panel)" class="card-actions text-secondary small">{{ panel.posted.length }} of {{ panel.seats.length }} posted</div></div>
    <div class="list-group list-group-flush">
      <div v-for="seat in panel.seats" :key="`${seat.kind}:${seat.name}`" class="list-group-item">
        <div class="row align-items-center g-2">
          <div class="col-auto"><span class="avatar avatar-sm" :class="authorTone(seat, words.person)">{{ authorInitial(seat, words.person) }}</span></div>
          <div class="col text-truncate"><div>{{ authorName(seat, words.person) }}<span class="text-secondary"> · {{ seat.kind }}</span></div></div>
          <div v-if="panelOpen(panel)" class="col-auto">
            <span v-if="posted(seat)" class="badge bg-green-lt"><IconCircleCheck class="icon me-1" />posted</span>
            <span v-else class="badge bg-secondary-lt"><IconHourglass class="icon me-1" />thinking</span>
          </div>
        </div>
      </div>
    </div>
    <div class="card-body">
      <div v-if="panel.timeBox" class="d-flex justify-content-between small mb-1"><span>Time box {{ timeBox(panel.timeBox) }}</span><span class="text-secondary">{{ panel.outcome === 'open' && panel.expired ? "Time's up" : '' }}</span></div>
      <span v-else>No time box</span>
    </div>
  </div>
</template>
