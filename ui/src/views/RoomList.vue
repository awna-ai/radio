<script setup lang="ts">
import { IconArrowsExchange, IconLink, IconMessages, IconScale, IconMessagePlus } from '@tabler/icons-vue'
import { TStatus } from 'tabler-vue'
import type { ListedRoom } from './useRooms'
import { useRadioWords } from '../words'
import { formatWhen } from '../when'
import { local, networkLabel, type Network, type RoomGroup } from '../networks'
import ScopeBadge from './ScopeBadge.vue'
defineProps<{ groups: RoomGroup<ListedRoom>[]; networks: Network[]; selected: string | null; now: number }>()
const emit = defineEmits<{ select: [key: string]; new: [] }>()
const words = useRadioWords()
</script>

<template>
  <div class="card">
    <div class="card-header"><h3 class="card-title">Rooms</h3>
      <div class="card-actions"><button type="button" class="btn btn-sm" @click="emit('new')"><IconMessagePlus class="icon me-1" />New room</button></div>
    </div>
    <div class="list-group list-group-flush">
      <template v-for="group in groups" :key="group.id">
        <div class="list-group-header d-flex align-items-center gap-2 flex-wrap">
          <bdi class="text-truncate">{{ group.label }}</bdi>
          <span v-if="group.id === local" class="text-secondary small ms-auto">Only you, here</span>
          <template v-else>
            <ScopeBadge :scope="group.scope" />
            <span v-if="group.network?.worksTogether" class="badge bg-teal-lt" title="Everyone turned on Work together: apps may act across this network, as on your own computers"><IconArrowsExchange class="icon me-1" />works together</span>
            <span v-if="group.network && group.network.state !== 'member'" class="text-secondary small ms-auto">{{ group.network.state }}</span>
          </template>
        </div>
        <button v-for="room in group.rooms" :key="room.key" type="button" class="list-group-item list-group-item-action"
                :class="{ active: room.key === selected }" :aria-current="room.key === selected ? 'true' : undefined" @click="emit('select', room.key)">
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
                <span v-if="room.sharedWith !== undefined" class="badge bg-indigo-lt ms-1"><IconLink class="icon me-1" />with <bdi>{{ networkLabel(room.sharedWith, networks) }}</bdi></span>
                <span v-if="room.unread" class="badge bg-primary text-primary-fg ms-1">{{ room.unread }} new</span>
              </div>
            </div>
          </div>
        </button>
      </template>
    </div>
  </div>
</template>
