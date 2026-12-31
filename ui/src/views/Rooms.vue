<script setup lang="ts">
import { computed, reactive, ref, watch } from 'vue'
import { IconMessagePlus, IconMessages } from '@tabler/icons-vue'
import { radioTransport } from '../transport'
import { useRadioWords } from '../words'
import { linkStoppedWords, local, noPostWords, openedHere, roomScope } from '../networks'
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
import HeldList from './HeldList.vue'
import Review from './Review.vue'
import Outside from './Outside.vue'
import { useHeld } from './useHeld'
import { useNewRoom } from './useNewRoom'
import { useReview } from './useReview'
import { useSharedLink } from './useSharedLink'
import { heldKey, type BoundMember, type LeakCheckPlace, type OutsideConversation } from '../held'
import { roomKey, type RoomAt } from '../rooms'
import type { PanelRef } from './usePanel'
const props = defineProps<{ onStartRadio?: () => unknown; onLeakCheck?: (text: string, to: LeakCheckPlace) => unknown; members?: readonly BoundMember[]; outside?: readonly OutsideConversation[]; onAskOutside?: (room: RoomAt) => unknown }>()
const emit = defineEmits<{ log: []; panel: [panel: PanelRef] }>()
const words = useRadioWords()
const transport = radioTransport.useBackend()
const { drafts, asks, postingIn, own, retryOwn, listed, groups, networks, networksError, more, openRoom, messages, outbox, note, status, loading, error, conversationError, now, select, sent, opened } = useRooms(transport, () => words.person)
const { held, heldError } = useHeld(transport, now)
const { reviewing, review, settled, edits, posters, steps, asked } = useReview(held)
/** Opens a held write above the room it goes to, where the list has that room. */
function openReview(id: string): void {
  reviewing.value = id
  const item = review.value
  if (!item) return
  void retryOwn({ network: item.network, scope: networks.value.find(network => network.id === item.network)?.scope ?? 'unknown' }, networks.value)
  const room = listed.value.find(room => room.key === heldKey(item))
  if (room && !room.panel) void select(room.key)
}
/** What the app may do with the open room outside, or null where there is nothing to show. */
const askOutside = computed(() => {
  const { onAskOutside } = props
  const room = openRoom.value
  if (!onAskOutside || !room || !networks.value.some(network => network.scope === 'external' && network.state === 'member')) return undefined
  return () => onAskOutside({ id: room.id, network: room.network })
})
const showOutside = computed(() => {
  const room = openRoom.value
  if (!room || !['local', 'personal', 'internal'].includes(roomScope(room, networks.value))) return false
  return askOutside.value !== undefined || (props.outside ?? []).some(item => roomKey(item.from) === room.key)
})
function selectRoom(key: string): void {
  reviewing.value = null
  const room = listed.value.find(room => room.key === key)
  if (room?.panel) emit('panel', { id: room.id, network: room.network })
  else void select(key)
}
const linkCounts = useSharedLink(radioTransport.useBackend(), () => openRoom.value, now)
/** Why the person can't write in the open room, or null when they can. */
const noPost = computed(() => {
  const at = openRoom.value?.network ?? local
  if (at === local) return null
  return noPostWords(networks.value.find(network => network.id === at) ?? null) ?? (openRoom.value && linkCounts.value === false ? linkStoppedWords(openRoom.value, networks.value) : null)
})
/** The messages the person ticks to bring into another room, by their numbers, for each room they choose in: a number means another message in another room. */
const ticked = ref(new Map<string, number[]>())
/** Those of the open room, or null while they don't choose there. */
const picks = computed({
  get: () => ticked.value.get(openRoom.value?.key ?? '') ?? null,
  set: seqs => {
    if (!openRoom.value) return
    if (seqs === null) ticked.value.delete(openRoom.value.key)
    else ticked.value.set(openRoom.value.key, seqs)
  },
})
/** What the dialog brings in. It is kept here, so it outlives a read that fails. */
const bringing = ref<{ room: ListedRoom; seqs: number[]; one: boolean } | null>(null)
/** Those of the room it was opened on only. */
const brought = computed(() => bringing.value !== null && openRoom.value?.key === bringing.value.room.key
  ? messages.value.filter(message => canPick(message) && bringing.value!.seqs.includes(message.seq)) : [])
function bring(seqs: number[], one: boolean): void { if (openRoom.value) bringing.value = { room: openRoom.value, seqs, one } }
function pickMore(): void {
  if (brought.value.length) picks.value = bringing.value!.seqs
  bringing.value = null
}
function broughtIn(written: boolean): void {
  const from = bringing.value?.room
  bringing.value = null
  if (written && from) ticked.value.delete(from.key)
}
const form = reactive(useNewRoom(transport, () => networks.value, opened))
// Once a poll, which is when the list can have the room.
watch(now, async () => {
  const room = listed.value.find(room => room.key === form.asked)
  if (!room) return
  await retryOwn(room, networks.value)
  // Somebody else may have opened one of this id meanwhile, or the person may have closed the form.
  if (form.asked !== room.key || !openedHere(room, own.value.get(room.network))) return
  form.close()
  selectRoom(room.key)
})
</script>

<template>
  <div v-if="loading" class="card"><div class="card-header"><h3 class="card-title">Rooms</h3></div><div class="card-body text-secondary">Loading rooms…</div></div>
  <NotRunning v-else-if="error" :error="error" what="Rooms" description="Rooms are saved, but no one can post until Radio starts again." :on-start-radio="onStartRadio" @log="emit('log')" />
  <NewRoom v-else-if="!listed.length && !held.length && form.creating" :form="form" :networks="networks" />
  <div v-else-if="!listed.length && !held.length" class="card"><div class="card-body"><div v-if="heldError !== null" class="alert alert-danger" role="alert">What waits for your review can't be read now: {{ heldError }}</div><div v-if="networksError !== null" class="alert alert-danger" role="alert">Your networks' rooms can't be read now: {{ networksError }}</div><div class="empty">
    <div class="empty-icon"><IconMessages class="icon" /></div>
    <p class="empty-title">No rooms yet</p>
    <p class="empty-subtitle text-secondary">Rooms appear here when an assistant or an app opens one. You can also open one yourself.</p>
    <div class="empty-action"><button type="button" class="btn btn-primary" @click="form.start"><IconMessagePlus class="icon me-1" />New room</button></div>
  </div></div></div>
  <div v-else class="row row-cards">
    <div class="col-12 col-lg-4">
      <div v-if="heldError !== null" class="alert alert-danger" role="alert">What waits for your review can't be read now: {{ heldError }}</div>
      <HeldList v-if="held.length" :held="held" :rooms="listed" :networks="networks" :selected="reviewing" :now="now" @select="openReview" />
      <NewRoom v-if="form.creating" :form="form" class="mb-3" :networks="networks" />
      <div v-if="networksError !== null" class="alert alert-danger" role="alert">Your networks' rooms can't be read now: {{ networksError }}</div>
      <div v-if="more" class="alert alert-secondary" role="status">A network has more rooms than this list takes, so some are left out.</div>
      <RoomList :groups="groups" :networks="networks" :selected="openRoom?.key ?? null" :now="now" @select="selectRoom" @new="form.start" />
    </div>
    <div class="col-12 col-lg-8">
      <Review v-if="review" :key="review.id" :held="review" :rooms="listed" :networks="networks" :own="own.get(review.network)" :members="members ?? []" :now="now" :asked="steps.get(review.id)" :on-leak-check="onLeakCheck" :on-asked="asked"
              :text="edits.get(review.id) ?? review.body" @update:text="edits.set(review.id, $event)" :poster="posters.get(review.id) ?? null" @update:poster="posters.set(review.id, $event)" />
      <div v-else-if="settled" class="alert alert-info" role="status">That no longer waits for your review: it was approved, declined or already sent, or Radio no longer keeps its room.</div>
      <OutsideAlert v-if="openRoom" :room="openRoom" :networks="networks" />
      <PickMessages v-if="openRoom && picks !== null" v-model="picks" :room="openRoom" :networks="networks" :messages="messages" :now="now" @bring="bring(picks, false)" @done="picks = null">
        <div v-if="conversationError" class="alert alert-danger" role="alert">{{ conversationError }}</div>
      </PickMessages>
      <Conversation v-else-if="openRoom" :room="openRoom" :networks="networks" :messages="messages" :outbox="outbox" :note="note" :status="status" :now="now" @bring="bring([$event], true)" @pick="picks = []">
        <div v-if="conversationError" class="alert alert-danger" role="alert">{{ conversationError }}</div>
        <div v-if="noPost !== null" class="card-footer text-secondary small text-break">{{ noPost }}</div>
        <Composer v-else :key="openRoom.key" :room="openRoom" :networks="networks" :own="own.get(openRoom.network)" :asked="asks.get(openRoom.key)" :posting="postingIn(openRoom.key)" :model-value="drafts.get(openRoom.key) ?? ''" @update:model-value="drafts.set(openRoom.key, $event)" @sent="sent" />
      </Conversation>
      <Outside v-if="openRoom && showOutside" :room="openRoom" :rooms="listed" :networks="networks" :held="held" :outside="outside ?? []" :on-ask-outside="askOutside" @review="openReview" @open="selectRoom" />
    </div>
  </div>
  <BringIn v-if="bringing" :from="openRoom?.key === bringing.room.key ? openRoom : bringing.room" :networks="networks" :now="now" :picked="brought" :messages="messages" :more="bringing.one" @closed="broughtIn" @more="pickMore" />
</template>
