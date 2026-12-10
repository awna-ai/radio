<script setup lang="ts">
import { ref } from 'vue'
import { IconMessagePlus, IconMessages, IconPlayerPlay, IconAlertTriangle } from '@tabler/icons-vue'
import { radioTransport } from '../transport'
import { useRadioWords } from '../words'
import { useRooms } from './useRooms'
import RoomList from './RoomList.vue'
import Conversation from './Conversation.vue'
import Composer from './Composer.vue'
import NewRoom from './NewRoom.vue'
defineProps<{ onStartRadio?: () => unknown }>()
const emit = defineEmits<{ log: [] }>()
const words = useRadioWords()
const creating = ref(false)
const { drafts, listed, openRoom, messages, status, loading, error, conversationError, now, select, sent, opened } = useRooms(radioTransport.useBackend(), () => words.person)
function created(room: string): void {
  creating.value = false
  opened(room)
}
</script>

<template>
  <div v-if="loading" class="card"><div class="card-header"><h3 class="card-title">Rooms</h3></div><div class="card-body text-secondary">Loading rooms…</div></div>
  <div v-else-if="error" class="alert" :class="error.kind === 'unreachable' ? 'alert-warning' : 'alert-danger'" role="alert">
    <div class="d-flex gap-2">
      <IconAlertTriangle class="icon alert-icon" />
      <div>
        <h4 class="alert-heading">{{ error.kind === 'unreachable' ? "Radio isn't running" : "Rooms can't be shown" }}</h4>
        <div class="alert-description">{{ error.kind === 'unreachable' ? 'Rooms are saved, but no one can post until Radio starts again.' : error.message }}</div>
        <div v-if="error.kind === 'unreachable'" class="btn-list mt-2">
          <button v-if="onStartRadio" type="button" class="btn btn-warning btn-sm" @click="onStartRadio()"><IconPlayerPlay class="icon me-1" />Start Radio</button>
          <button type="button" class="btn btn-sm" @click="emit('log')">See the log</button>
        </div>
      </div>
    </div>
  </div>
  <NewRoom v-else-if="!listed.length && creating" :on-created="created" @cancel="creating = false" />
  <div v-else-if="!listed.length" class="card"><div class="card-body"><div class="empty">
    <div class="empty-icon"><IconMessages class="icon" /></div>
    <p class="empty-title">No rooms yet</p>
    <p class="empty-subtitle text-secondary">Rooms appear here when an assistant or an app opens one. You can also open one yourself.</p>
    <div class="empty-action"><button type="button" class="btn btn-primary" @click="creating = true"><IconMessagePlus class="icon me-1" />New room</button></div>
  </div></div></div>
  <div v-else class="row row-cards">
    <div class="col-12 col-lg-4">
      <NewRoom v-if="creating" class="mb-3" :on-created="created" @cancel="creating = false" />
      <RoomList :rooms="listed" :selected="openRoom?.id ?? null" :now="now" @select="select" @new="creating = true" />
    </div>
    <div class="col-12 col-lg-8">
      <Conversation v-if="openRoom" :room="openRoom" :messages="messages" :status="status" :now="now">
        <div v-if="conversationError" class="alert alert-danger" role="alert">{{ conversationError }}</div>
        <Composer :key="openRoom.id" :room="openRoom.id" :model-value="drafts.get(openRoom.id) ?? ''" @update:model-value="drafts.set(openRoom.id, $event)" @sent="(event) => sent(event.room, event.body)" />
      </Conversation>
    </div>
  </div>
</template>
