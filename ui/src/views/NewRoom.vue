<script setup lang="ts">
import { computed, onMounted, ref, useId, watch } from 'vue'
import { createRoom } from '../rooms'
import { isRoomId, roomIdFrom } from '../roomIds'
import { radioTransport, RadioError } from '../transport'
const props = defineProps<{ onCreated: (room: string) => void }>()
const emit = defineEmits<{ cancel: [] }>()
const transport = radioTransport.useBackend()
const titleId = useId()
const roomId = useId()
const titleInput = ref<HTMLInputElement | null>(null)
const title = ref('')
const room = ref('')
const edited = ref(false)
const sending = ref(false)
const error = ref<string | null>(null)
const disabled = computed(() => sending.value || !title.value.trim() || !isRoomId(room.value))
watch(title, () => {
  if (!edited.value) room.value = roomIdFrom(title.value)
  error.value = null
})
watch(room, () => { error.value = null })
function editRoom(event: Event): void {
  room.value = (event.target as HTMLInputElement).value
  edited.value = room.value !== ''
}
onMounted(() => titleInput.value?.focus())
async function submit(): Promise<void> {
  if (disabled.value) return
  sending.value = true
  const id = room.value
  let ok = false
  try {
    await createRoom(transport, id, title.value)
    ok = true
  } catch (reason) {
    error.value = reason instanceof RadioError && reason.kind === 'unreachable'
      ? "Radio isn't reachable, so the room wasn't opened."
      : reason instanceof RadioError && reason.kind === 'unreadable'
        ? "Radio's answer couldn't be read; check the room list before trying again."
        : `Radio refused it: ${(reason as Error).message}`
  } finally { sending.value = false }
  if (ok) props.onCreated(id)
}
</script>

<template>
  <form class="card" @submit.prevent="submit">
    <div class="card-header"><h3 class="card-title">New room</h3></div>
    <div class="card-body">
      <div class="mb-3">
        <label class="form-label" :for="titleId">Title</label>
        <input :id="titleId" ref="titleInput" v-model="title" type="text" class="form-control" maxlength="120" :readonly="sending" />
      </div>
      <label class="form-label" :for="roomId">Room id</label>
      <input :id="roomId" :value="room" type="text" class="form-control" maxlength="64" autocomplete="off" spellcheck="false" :readonly="sending" @input="editRoom" />
      <div class="form-hint" :class="{ 'text-danger': room !== '' && !isRoomId(room) }">Made from the title. Letters, digits, dots, dashes and underscores, at most 64.</div>
    </div>
    <div class="card-footer">
      <div class="btn-list">
        <button type="submit" class="btn btn-primary" :disabled="disabled">Open room</button>
        <button type="button" class="btn" :disabled="sending" @click="emit('cancel')">Cancel</button>
      </div>
      <div v-if="error" class="invalid-feedback d-block">{{ error }}</div>
    </div>
  </form>
</template>
