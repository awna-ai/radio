<script setup lang="ts">
import { computed } from 'vue'
import { IconMessages, IconScale, IconWorld } from '@tabler/icons-vue'
import { heldKey, heldTitle, type HeldWrite, type OutsideConversation } from '../held'
import { type Network } from '../networks'
import { roomKey } from '../rooms'
import Place from './Place.vue'
import type { ListedRoom } from './useRooms'
const props = defineProps<{ room: ListedRoom; rooms: ListedRoom[]; networks: Network[]; held: HeldWrite[]; outside: readonly OutsideConversation[]; onAskOutside?: () => unknown }>()
const emit = defineEmits<{ review: [id: string]; open: [key: string] }>()
const items = computed(() => props.outside.filter(item => roomKey(item.from) === props.room.key).map(({ to }) => {
  const key = roomKey(to)
  const room = props.rooms.find(item => item.key === key)
  const held = props.held.filter(item => heldKey(item) === key)
  return { key, room, held, title: room?.title ?? (held[0] ? heldTitle(held[0], props.rooms) : to.id),
    place: { network: to.network, scope: props.networks.find(item => item.id === to.network)?.scope ?? 'unknown', sharedWith: room ? room.sharedWith : held[0]?.sharedWith } }
}))
</script>

<template>
  <!-- The pairs are the host app's: Radio never knows which room asked. -->
  <div class="card mt-3" data-outside>
    <div class="card-header"><h3 class="card-title">Outside conversations</h3></div>
    <div v-if="items.length" class="list-group list-group-flush">
      <div v-for="item in items" :key="item.key" class="list-group-item">
        <div class="d-flex gap-2 align-items-center mb-1"><span class="avatar avatar-sm bg-yellow-lt"><component :is="item.room?.panel ? IconScale : IconMessages" class="icon" /></span><bdi class="fw-bold text-truncate">{{ item.title }}</bdi></div>
        <div class="text-secondary small mb-2"><Place :room="item.place" :networks="networks" /></div>
        <div v-if="item.held.length" class="small mb-2"><span class="badge bg-yellow text-yellow-fg me-1">{{ item.held.length }}</span>{{ ' ' }}waiting for your review</div>
        <div class="btn-list">
          <button v-if="item.held[0]" type="button" class="btn btn-sm btn-primary" @click="emit('review', item.held[0].id)">Review</button>
          <button v-if="item.room" type="button" class="btn btn-sm" @click="emit('open', item.key)">Open</button>
        </div>
      </div>
    </div>
    <div class="card-footer">
      <button v-if="onAskOutside" type="button" class="btn btn-sm" @click="onAskOutside()"><IconWorld class="icon me-1" />Ask an external network…</button>
      <div class="form-hint" :class="{ 'mt-2': onAskOutside }">Replies stay in the other network. Radio tells nobody there which room asked.</div>
    </div>
  </div>
</template>
