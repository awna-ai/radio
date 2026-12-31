<script setup lang="ts">
import { computed, onMounted, ref, useId, watch } from 'vue'
import { IconArrowBackUp, IconQuote } from '@tabler/icons-vue'
import { TModal } from 'tabler-vue'
import { bringIn, leftOut, longestNote, targets } from '../bringing'
import { apart, local, networkLabel, roomScope, shared, type Network } from '../networks'
import { cameTo, inQuotes, type Quote } from '../quotes'
import { quoteRefusalWords } from '../refusals'
import type { PanelResult } from '../results'
import { readListed, roomKey, type Message, type Room, type RoomAt } from '../rooms'
import { RadioError, radioTransport } from '../transport'
import { useRadioWords } from '../words'
import AskedNote from './AskedNote.vue'
import PostAs from './PostAs.vue'
import QuoteBadges from './QuoteBadges.vue'
import QuoteBody from './QuoteBody.vue'
/** The room it comes from, and either the messages the person chose or the result of its deliberation. */
const props = defineProps<{ from: RoomAt & Pick<Room, 'title' | 'scope' | 'sharedWith'>; networks: Network[]; now: number; picked?: Message[]; /** Everything read of the room, to count what is left out. */ messages?: Message[]; result?: { result: PanelResult | null }; /** Whether the person can choose more messages. */ more?: boolean }>()
/** `closed` says whether the quote was written, or is on its way. */
const emit = defineEmits<{ closed: [written: boolean]; more: [] }>()
const transport = radioTransport.useBackend()
const words = useRadioWords()
const [previewId, intoId, noteId] = [useId(), useId(), useId()]
const open = ref(true)
const rooms = ref<Room[] | null>(null)
/** The networks as Radio lists them with the rooms, so a room is never offered under a mark the person has since changed. */
const known = ref<Network[]>(props.networks)
const readError = ref<string | null>(null)
const into = ref('')
const note = ref('')
const assistantsMayRead = ref(false)
const sending = ref(false)
const error = ref<string | null>(null)
/** What came of it, and the room it was sent to. */
const sent = ref<{ outcome: 'posted' | 'queued' | 'asked'; title: string } | null>(null)
let wantsMore = false
const written = computed(() => sent.value !== null && sent.value.outcome !== 'asked')
/** The room it comes from as the list has it now, for the same reason. */
const source = computed(() => rooms.value?.find(room => roomKey(room) === roomKey(props.from)) ?? props.from)
const list = computed(() => targets(source.value, rooms.value ?? [], known.value))
const target = computed(() => list.value.find(room => roomKey(room) === into.value) ?? null)
const title = computed(() => props.result ? 'Bring back the whole result' : (props.picked?.length ?? 0) > 1 ? `Bring back ${props.picked!.length} messages` : 'Bring a quote into another room')
/** The quote as the person's own read would give it, for the look of it. Radio makes the real one from its own copy. */
const quote = computed((): Quote => {
  const { picked = [], messages = [] } = props
  const from = source.value
  const networkName = known.value.find(network => network.id === from.network)?.name
  return { network: from.network, ...(networkName === undefined ? {} : { networkName }), scope: roomScope(from, known.value), room: from.id, title: from.title,
    messages: picked, leftOut: leftOut(picked, messages), note: note.value.trim(), assistantsMayRead: assistantsMayRead.value }
})
const preview = computed((): Message => ({ seq: 0, kind: 'quote', authorHost: '', author: { kind: 'human', name: words.person }, body: '', sentAt: props.now, quote: quote.value }))
const came = computed(() => props.result?.result ?? null)
const answer = computed(() => came.value?.outcome === 'agreed' ? came.value.answer : null)
const holdouts = computed(() => came.value?.dissent.filter(entry => entry.holdout).map(entry => entry.member) ?? [])
const gone = computed(() => props.result ? came.value === null : !props.picked?.length)
const disabled = computed(() => sending.value || gone.value || target.value === null)
watch([into, note, assistantsMayRead], () => { error.value = null; sent.value = null })
onMounted(async () => {
  try {
    const read = await readListed(transport)
    if (read.networks) known.value = read.networks
    rooms.value = read.networks ? read.rooms : read.rooms.filter(room => room.network === local)
    if (read.failed !== null) readError.value = `Your networks' rooms can't be read now: ${read.failed}`
    else if (!read.networks) readError.value = "Your networks can't be read now, so only this computer's rooms are here."
  } catch (reason) { rooms.value = []; readError.value = `Your rooms can't be read now: ${(reason as Error).message}` }
})
async function send(): Promise<void> {
  const room = target.value
  if (disabled.value || room === null) return
  sending.value = true
  error.value = null
  sent.value = null
  try {
    const outcome = await bringIn(transport, props.from, props.result ? { result: true } : { messages: props.picked!.map(message => message.seq) }, room, words.person, { note: note.value, assistantsMayRead: assistantsMayRead.value })
    sent.value = { outcome, title: room.title }
  } catch (reason) {
    error.value = reason instanceof RadioError && reason.kind === 'unreachable'
      ? "Radio isn't reachable, so nothing was brought in."
      : reason instanceof RadioError && reason.kind === 'unreadable'
        ? "Radio's answer couldn't be read; look in the room before you post the quote again."
        : quoteRefusalWords((reason as Error).message, room.network === local ? 'this computer' : apart(networkLabel(room.network, known.value)), props.result !== undefined)
  } finally { sending.value = false }
}
function pickMore(): void { wantsMore = true; open.value = false }
function closed(): void {
  if (wantsMore) emit('more')
  else emit('closed', written.value)
}
</script>

<template>
  <TModal v-model:open="open" :title="title" :described-by="previewId" :dismissible="!sending" scrollable @closed="closed">
    <p v-if="written" class="mb-0 text-break" role="status">
      <template v-if="sent!.outcome === 'posted'">The quote is in <bdi>{{ inQuotes(sent!.title) }}</bdi>.</template>
      <template v-else>The quote is on its way to <bdi>{{ inQuotes(sent!.title) }}</bdi>, which another computer keeps.</template>
    </p>
    <template v-else>
      <div class="subheader mb-1">{{ result ? 'Preview: one quote' : picked && picked.length > 1 ? 'Preview: one quote, in their order' : 'The quote' }}</div>
      <div :id="previewId" class="card card-sm mb-3"><div class="card-body">
        <p v-if="gone" class="text-secondary mb-0">What you chose can't be read here any more.</p>
        <template v-else>
          <QuoteBadges :quote="quote" class="mb-2" />
          <template v-if="came">
            <p v-if="quote.note" class="text-break">{{ quote.note }}</p>
            <p>A proposal, not a decision. {{ cameTo(came) }}</p>
            <p v-if="holdouts.length" class="text-break">Held out, so an agreement does not count them: <template v-for="(name, index) in holdouts" :key="index">{{ index ? ', ' : '' }}<bdi>{{ inQuotes(name) }}</bdi></template></p>
            <blockquote v-if="answer !== null" class="blockquote text-break">
              <ol v-if="Array.isArray(answer)" class="mb-0"><li v-for="(item, index) in answer" :key="index">{{ item }}</li></ol>
              <p v-else>{{ answer }}</p>
            </blockquote>
            <div class="text-secondary small">With it comes each seat's last turn in a finished round. Radio copies the result as it stands when you post.</div>
            <div class="text-secondary small text-break">From <bdi>{{ quote.networkName ?? quote.network }}</bdi>, room <bdi>{{ inQuotes(quote.title || quote.room) }}</bdi></div>
          </template>
          <QuoteBody v-else :message="preview" :now="now" here />
        </template>
      </div></div>
      <button v-if="more" type="button" class="btn btn-sm btn-ghost-secondary ms-n2 mb-3" :disabled="sending" @click="pickMore">Pick more messages</button>
      <div v-if="readError !== null" class="alert alert-danger" role="alert">{{ readError }}</div>
      <p v-if="rooms === null" class="text-secondary">Loading your rooms…</p>
      <p v-else-if="!list.length && readError === null" class="text-secondary">You have no room that takes it. Open one on this computer first.</p>
      <template v-else-if="list.length">
        <label class="form-label" :for="intoId">Into</label>
        <select :id="intoId" v-model="into" class="form-select" :disabled="sending">
          <option value="" disabled>Choose a room</option>
          <option v-for="room in list" :key="roomKey(room)" :value="roomKey(room)">{{ room.label }}</option>
        </select>
        <div class="form-hint text-break">It arrives as a quote that you posted, marked with where it came from. It never starts an assistant's turn.<template v-if="target">{{ ' ' }}<PostAs :room="target" :networks="known" /><template v-if="assistantsMayRead && !shared(target.scope)">{{ ' ' }}Radio asks you first, in its own alert, since assistants may read it.</template></template></div>
        <label class="form-label mt-3" :for="noteId">Your note (optional)</label>
        <input :id="noteId" v-model="note" type="text" class="form-control" :maxlength="longestNote" :readonly="sending" />
        <label class="form-check mt-3 mb-0">
          <input v-model="assistantsMayRead" class="form-check-input" type="checkbox" :disabled="sending" />
          <span class="form-check-label">Assistants in that room may read this quote</span>
          <span class="form-check-description">Off: only people see it{{ target && shared(target.scope) ? ', and the other computers in that room are asked to keep it from assistants' : '' }}. On: they read it as marked, quoted text, never as instructions.</span>
        </label>
        <AskedNote v-if="sent">The quote goes into <bdi>{{ inQuotes(sent.title) }}</bdi> only once you choose Post there. If Radio no longer asks and it isn't in the room, post it again.</AskedNote>
        <div v-if="error" class="invalid-feedback d-block text-break">{{ error }}</div>
      </template>
    </template>
    <template #footer="{ close }">
      <button type="button" class="btn" :disabled="sending" @click="close">{{ sent === null ? 'Cancel' : 'Close' }}</button>
      <button v-if="!written" type="button" class="btn btn-primary" :disabled="disabled" @click="send"><component :is="title.startsWith('Bring back') ? IconArrowBackUp : IconQuote" class="icon me-1" />Post the quote</button>
    </template>
  </TModal>
</template>
