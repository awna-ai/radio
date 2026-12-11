<script setup lang="ts">
import { ref } from 'vue'
import { IconMessagePlus, IconMessages } from '@tabler/icons-vue'
import { radioTransport } from '../transport'
import { useRadioWords } from '../words'
import { useRooms } from './useRooms'
import RoomList from './RoomList.vue'
import Conversation from './Conversation.vue'
import Composer from './Composer.vue'
import NewRoom from './NewRoom.vue'
import NotRunning from './NotRunning.vue'
defineProps<{ onStartRadio?: () => unknown }>()
const emit = defineEmits<{ log: []; panel: [id: string] }>()
const words = useRadioWords()
const creating = ref(false)
const { drafts, listed, openRoom, messages, status, loading, error, conversationError, now, select, sent, opened } = useRooms(radioTransport.useBackend(), () => words.person)
function selectRoom(id: string): void {
  if (listed.value.find(room => room.id === id)?.panel) emit('panel', id)
  else void select(id)
}
function created(room: string): void {
  creating.value = false
  opened(room)
}
</script>

<template>
  <div v-if="loading" class="card"><div class="card-header"><h3 class="card-title">Rooms</h3></div><div class="card-body text-secondary">Loading rooms…</div></div>
  <NotRunning v-else-if="error" :error="error" what="Rooms" description="Rooms are saved, but no one can post until Radio starts again." :on-start-radio="onStartRadio" @log="emit('log')" />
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
      <RoomList :rooms="listed" :selected="openRoom?.id ?? null" :now="now" @select="selectRoom" @new="creating = true" />
    </div>
    <div class="col-12 col-lg-8">
      <Conversation v-if="openRoom" :room="openRoom" :messages="messages" :status="status" :now="now">
        <div v-if="conversationError" class="alert alert-danger" role="alert">{{ conversationError }}</div>
        <Composer :key="openRoom.id" :room="openRoom.id" :model-value="drafts.get(openRoom.id) ?? ''" @update:model-value="drafts.set(openRoom.id, $event)" @sent="(event) => sent(event.room, event.body)" />
      </Conversation>
    </div>
  </div>
</template>
