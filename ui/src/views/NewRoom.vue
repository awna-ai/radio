<script setup lang="ts">
import { computed, onMounted, ref, useId, watch } from 'vue'
import { local, networkLabel, shared, type Network } from '../networks'
import { refusalWords } from '../refusals'
import { createRoom, roomKey } from '../rooms'
import { isRoomId, roomIdFrom } from '../roomIds'
import { radioTransport, RadioError } from '../transport'
import AskedNote from './AskedNote.vue'
const props = defineProps<{ networks: Network[]; onCreated: (room: string) => void }>()
const emit = defineEmits<{ cancel: [] }>()
/** The key of the room Radio asks the person about, or null. */
const asked = defineModel<string | null>('asked', { default: null })
const transport = radioTransport.useBackend()
const titleId = useId()
const roomId = useId()
const whereId = useId()
const titleInput = ref<HTMLInputElement | null>(null)
const title = ref('')
const room = ref('')
const where = ref(local)
const edited = ref(false)
const sending = ref(false)
const error = ref<string | null>(null)
const open = computed(() => props.networks.filter(network => network.state === 'member'))
const network = computed(() => open.value.find(item => item.id === where.value) ?? null)
const disabled = computed(() => sending.value || !title.value.trim() || !isRoomId(room.value) || (where.value !== local && network.value === null))
watch(title, () => { if (!edited.value) room.value = roomIdFrom(title.value) })
watch([title, room, where], () => { error.value = null; asked.value = null })
function editRoom(event: Event): void {
  room.value = (event.target as HTMLInputElement).value
  edited.value = room.value !== ''
}
onMounted(() => titleInput.value?.focus())
async function submit(): Promise<void> {
  if (disabled.value) return
  sending.value = true
  error.value = null
  const at = { id: room.value, network: where.value }
  let outcome: 'opened' | 'asked' | null = null
  try { outcome = await createRoom(transport, at, title.value) } catch (reason) {
    error.value = reason instanceof RadioError && reason.kind === 'unreachable'
      ? "Radio isn't reachable, so the room wasn't opened."
      : reason instanceof RadioError && reason.kind === 'unreadable'
        ? "Radio's answer couldn't be read; check the room list before trying again."
        : refusalWords((reason as Error).message, networkLabel(at.network, props.networks))
  } finally { sending.value = false }
  if (outcome === 'asked') asked.value = roomKey(at)
  else if (outcome === 'opened') props.onCreated(roomKey(at))
}
/** A network's name is its founder's words, so it is kept apart from the words around it. An option holds no element to do that. */
function apart(text: string): string { return `\u2068${text}\u2069` }
</script>

<template>
  <form class="card" @submit.prevent="submit">
    <div class="card-header"><h3 class="card-title">New room</h3></div>
    <div class="card-body">
      <div class="mb-3">
        <label class="form-label" :for="titleId">Title</label>
        <input :id="titleId" ref="titleInput" v-model="title" type="text" class="form-control" maxlength="120" :readonly="sending" />
      </div>
      <div v-if="open.length" class="mb-3">
        <label class="form-label" :for="whereId">Where</label>
        <select :id="whereId" v-model="where" class="form-select" :disabled="sending">
          <option :value="local">This computer: only you, here</option>
          <option v-for="item in open" :key="item.id" :value="item.id">{{ apart(networkLabel(item.id, networks)) }} ({{ item.scope }})</option>
        </select>
        <div v-if="network" class="form-hint">{{ shared(network.scope) ? "Radio asks you first, in its own alert. Only this computer is in the room until others are invited, which this screen can't do yet." : 'All of your computers in this network get the room.' }}</div>
      </div>
      <label class="form-label" :for="roomId">Room id</label>
      <input :id="roomId" :value="room" type="text" class="form-control" maxlength="64" autocomplete="off" spellcheck="false" :readonly="sending" @input="editRoom" />
      <div class="form-hint" :class="{ 'text-danger': room !== '' && !isRoomId(room) }">Made from the title. Letters, digits, dots, dashes and underscores, at most 64.</div>
    </div>
    <div class="card-footer">
      <div class="btn-list">
        <button type="submit" class="btn btn-primary" :disabled="disabled">Open room</button>
        <button type="button" class="btn" :disabled="sending" @click="emit('cancel')">{{ asked === null ? 'Cancel' : 'Close' }}</button>
      </div>
      <AskedNote v-if="asked !== null">The room opens here once you say yes there. If you said no, or it ran out, choose Open room again.</AskedNote>
      <div v-if="error" class="invalid-feedback d-block text-break">{{ error }}</div>
    </div>
  </form>
</template>
