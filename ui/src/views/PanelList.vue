<script setup lang="ts">
import { IconScale } from '@tabler/icons-vue'
import { TStatus } from 'tabler-vue'
import { radioTransport } from '../transport'
import { useRadioWords } from '../words'
import { formatWhen } from '../when'
import { outcomeWords, panelOpen } from '../panels'
import { usePanelList } from './usePanelList'
import { local } from '../networks'
import type { PanelRef } from './usePanel'
import NotRunning from './NotRunning.vue'
import Place from './Place.vue'
defineProps<{ onStartRadio?: () => unknown }>()
const emit = defineEmits<{ panel: [panel: PanelRef]; log: [] }>()
const words = useRadioWords()
const { listed, networks, networksError, more, loading, error, now } = usePanelList(radioTransport.useBackend())
</script>

<template>
  <NotRunning v-if="error" :error="error" :what="words.deliberations" :description="`${words.deliberations} are saved, but no seat can take a turn until Radio starts again.`" :on-start-radio="onStartRadio" @log="emit('log')" />
  <div v-else-if="!loading && !listed.length" class="card"><div class="card-body"><div class="empty">
    <div class="empty-icon"><IconScale class="icon" /></div>
    <p class="empty-title">No {{ words.deliberations.toLowerCase() }} yet</p>
    <p v-if="networksError !== null" class="text-danger" role="alert">Your networks' {{ words.deliberations.toLowerCase() }} can't be read now: {{ networksError }}</p>
    <p v-if="more" class="text-secondary" role="status">A network has more rooms than this screen lists, so some {{ words.deliberations.toLowerCase() }} may be left out.</p>
    <p class="empty-subtitle text-secondary">A {{ words.deliberation.toLowerCase() }} appears here when an app asks several assistants one question.</p>
  </div></div></div>
  <div v-else class="card">
    <div class="card-header"><h3 class="card-title">{{ words.deliberations }}</h3></div>
    <div v-if="loading" class="card-body text-secondary">Loading {{ words.deliberations.toLowerCase() }}…</div>
    <div v-if="networksError !== null" class="card-body text-danger" role="alert">Your networks' {{ words.deliberations.toLowerCase() }} can't be read now: {{ networksError }}</div>
    <div v-if="more" class="card-body text-secondary" role="status">A network has more rooms than this screen lists, so some {{ words.deliberations.toLowerCase() }} may be left out.</div>
    <div v-if="!loading" class="list-group list-group-flush">
      <button v-for="room in listed" :key="room.key" type="button" class="list-group-item list-group-item-action" @click="emit('panel', { id: room.id, network: room.network })">
        <div class="d-flex align-items-start gap-2">
          <span class="avatar avatar-sm bg-yellow-lt"><IconScale class="icon" /></span>
          <div class="flex-fill text-truncate">
            <div class="d-flex justify-content-between gap-2"><span class="fw-bold text-truncate">{{ room.title }}</span><span class="text-secondary small">{{ formatWhen(room.created, now) }}</span></div>
            <div class="text-secondary small text-truncate">
              <template v-if="panelOpen(room.panel)">Round {{ room.panel.round + 1 }} · {{ room.panel.posted.length }} of {{ room.panel.seats.length }} {{ room.panel.posted.length === 1 ? 'has' : 'have' }} posted</template>
              <template v-else>{{ outcomeWords(room.panel) }}</template>
            </div>
            <div v-if="panelOpen(room.panel)" class="mt-1"><TStatus color="green" dot animated>in progress</TStatus></div>
            <div v-if="room.network !== local" class="mt-1 text-secondary small"><Place :room="room" :networks="networks" /></div>
          </div>
        </div>
      </button>
    </div>
  </div>
</template>
