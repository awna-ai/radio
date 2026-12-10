<script setup lang="ts">
import { IconMessages, IconScale, IconMessagePlus } from '@tabler/icons-vue'
import { TStatus } from 'tabler-vue'
import type { ListedRoom } from './useRooms'
import { useRadioWords } from '../words'
import { formatWhen } from '../when'
defineProps<{ rooms: ListedRoom[]; selected: string | null; now: number }>()
const emit = defineEmits<{ select: [id: string]; new: [] }>()
const words = useRadioWords()
</script>

<template>
  <div class="card">
    <div class="card-header"><h3 class="card-title">Rooms</h3>
      <div class="card-actions"><button type="button" class="btn btn-sm" @click="emit('new')"><IconMessagePlus class="icon me-1" />New room</button></div>
    </div>
    <div class="list-group list-group-flush">
      <button v-for="room in rooms" :key="room.id" type="button" class="list-group-item list-group-item-action"
              :class="{ active: room.id === selected }" :aria-current="room.id === selected ? 'true' : undefined" @click="emit('select', room.id)">
        <div class="d-flex align-items-start gap-2">
          <span class="avatar avatar-sm" :class="room.panel ? 'bg-yellow-lt' : 'bg-secondary-lt'"><component :is="room.panel ? IconScale : IconMessages" class="icon" /></span>
          <div class="flex-fill text-truncate">
            <div class="d-flex justify-content-between gap-2">
              <span class="fw-bold text-truncate">{{ room.title }}</span>
              <span class="text-secondary small">{{ formatWhen(room.when, now) }}</span>
            </div>
            <div class="text-secondary small text-truncate">{{ room.preview }}</div>
            <div class="mt-1">
              <span v-if="room.panel" class="badge bg-yellow-lt">{{ words.deliberation }}</span>
              <TStatus v-if="room.panel?.outcome === 'open' && !room.panel.expired" color="green" dot animated class="ms-1">in progress</TStatus>
              <span v-if="room.unread" class="badge bg-primary text-primary-fg ms-1">{{ room.unread }} new</span>
            </div>
          </div>
        </div>
      </button>
    </div>
  </div>
</template>
