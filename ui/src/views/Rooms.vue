<script setup lang="ts">
import { computed, ref, watch } from 'vue'
import { IconMessagePlus, IconMessages } from '@tabler/icons-vue'
import { radioTransport } from '../transport'
import { useRadioWords } from '../words'
import { local, noPostWords, openedHere } from '../networks'
import { canPick } from '../bringing'
import { useRooms, type ListedRoom } from './useRooms'
import BringIn from './BringIn.vue'
import PickMessages from './PickMessages.vue'
import RoomList from './RoomList.vue'
import Conversation from './Conversation.vue'
import Composer from './Composer.vue'
import NewRoom from './NewRoom.vue'
import NotRunning from './NotRunning.vue'
import OutsideAlert from './OutsideAlert.vue'
import type { PanelRef } from './usePanel'
defineProps<{ onStartRadio?: () => unknown }>()
const emit = defineEmits<{ log: []; panel: [panel: PanelRef] }>()
const words = useRadioWords()
const creating = ref(false)
const { drafts, asks, own, retryOwn, listed, groups, networks, networksError, more, openRoom, messages, outbox, note, status, loading, error, conversationError, now, select, sent, opened } = useRooms(radioTransport.useBackend(), () => words.person)
function selectRoom(key: string): void {
  const room = listed.value.find(room => room.key === key)
  if (room?.panel) emit('panel', { id: room.id, network: room.network })
  else void select(key)
}
/** Why the person can't write in the open room, or null when they can. */
const noPost = computed(() => {
  const at = openRoom.value?.network ?? local
  return at === local ? null : noPostWords(networks.value.find(network => network.id === at) ?? null)
})
/** The messages the person ticks to bring into another room, by their numbers, or null while they don't choose. */
const picks = ref<number[] | null>(null)
/** What the dialog brings in. It is kept here, so it outlives a read that fails. */
const bringing = ref<{ room: ListedRoom; seqs: number[]; one: boolean } | null>(null)
watch(() => openRoom.value?.key, () => { picks.value = null })
/** Those of the room it was opened on only: a number means another message in another room. */
const brought = computed(() => bringing.value !== null && openRoom.value?.key === bringing.value.room.key
  ? messages.value.filter(message => canPick(message) && bringing.value!.seqs.includes(message.seq)) : [])
function bring(seqs: number[], one: boolean): void { if (openRoom.value) bringing.value = { room: openRoom.value, seqs, one } }
function pickMore(): void {
  picks.value = brought.value.length ? bringing.value!.seqs : null
  bringing.value = null
}
function broughtIn(written: boolean): void {
  bringing.value = null
  if (written) picks.value = null
}
/** The key of the new room Radio asks the person about while its form is open. */
const askedRoom = ref<string | null>(null)
function closeForm(): void { creating.value = false; askedRoom.value = null }
function created(room: string): void {
  closeForm()
  opened(room)
}
// Once a poll, which is when the list can have the room.
watch(now, async () => {
  const room = listed.value.find(room => room.key === askedRoom.value)
  if (!room) return
  await retryOwn(room, networks.value)
  // Somebody else may have opened one of this id meanwhile, or the person may have closed the form.
  if (askedRoom.value !== room.key || !openedHere(room, own.value.get(room.network))) return
  closeForm()
  selectRoom(room.key)
})
</script>

<template>
  <div v-if="loading" class="card"><div class="card-header"><h3 class="card-title">Rooms</h3></div><div class="card-body text-secondary">Loading rooms…</div></div>
  <NotRunning v-else-if="error" :error="error" what="Rooms" description="Rooms are saved, but no one can post until Radio starts again." :on-start-radio="onStartRadio" @log="emit('log')" />
  <NewRoom v-else-if="!listed.length && creating" v-model:asked="askedRoom" :networks="networks" :on-created="created" @cancel="closeForm" />
  <div v-else-if="!listed.length" class="card"><div class="card-body"><div v-if="networksError !== null" class="alert alert-danger" role="alert">Your networks' rooms can't be read now: {{ networksError }}</div><div class="empty">
    <div class="empty-icon"><IconMessages class="icon" /></div>
    <p class="empty-title">No rooms yet</p>
    <p class="empty-subtitle text-secondary">Rooms appear here when an assistant or an app opens one. You can also open one yourself.</p>
    <div class="empty-action"><button type="button" class="btn btn-primary" @click="creating = true"><IconMessagePlus class="icon me-1" />New room</button></div>
  </div></div></div>
  <div v-else class="row row-cards">
    <div class="col-12 col-lg-4">
      <NewRoom v-if="creating" v-model:asked="askedRoom" class="mb-3" :networks="networks" :on-created="created" @cancel="closeForm" />
      <div v-if="networksError !== null" class="alert alert-danger" role="alert">Your networks' rooms can't be read now: {{ networksError }}</div>
      <div v-if="more" class="alert alert-secondary" role="status">A network has more rooms than this list takes, so some are left out.</div>
      <RoomList :groups="groups" :networks="networks" :selected="openRoom?.key ?? null" :now="now" @select="selectRoom" @new="creating = true" />
    </div>
    <div class="col-12 col-lg-8">
      <OutsideAlert v-if="openRoom" :room="openRoom" :networks="networks" />
      <PickMessages v-if="openRoom && picks !== null" v-model="picks" :room="openRoom" :networks="networks" :messages="messages" :now="now" @bring="bring(picks, false)" @done="picks = null">
        <div v-if="conversationError" class="alert alert-danger" role="alert">{{ conversationError }}</div>
      </PickMessages>
      <Conversation v-else-if="openRoom" :room="openRoom" :networks="networks" :messages="messages" :outbox="outbox" :note="note" :status="status" :now="now" @bring="bring([$event], true)" @pick="picks = []">
        <div v-if="conversationError" class="alert alert-danger" role="alert">{{ conversationError }}</div>
        <div v-if="noPost !== null" class="card-footer text-secondary small text-break">{{ noPost }}</div>
        <Composer v-else :key="openRoom.key" :room="openRoom" :networks="networks" :own="own.get(openRoom.network)" :asked="asks.get(openRoom.key)" :model-value="drafts.get(openRoom.key) ?? ''" @update:model-value="drafts.set(openRoom.key, $event)" @sent="sent" />
      </Conversation>
    </div>
  </div>
  <BringIn v-if="bringing" :from="openRoom?.key === bringing.room.key ? openRoom : bringing.room" :networks="networks" :now="now" :picked="brought" :messages="messages" :more="bringing.one" @closed="broughtIn" @more="pickMore" />
</template>
