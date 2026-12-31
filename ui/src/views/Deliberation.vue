<script setup lang="ts">
import { TStatus } from 'tabler-vue'
import { radioTransport } from '../transport'
import { useRadioWords } from '../words'
import { formatWhen } from '../when'
import { outcomeWords, panelOpen } from '../panels'
import { usePanel } from './usePanel'
import { usePost } from './usePost'
import { useSharedLink } from './useSharedLink'
import BringIn from './BringIn.vue'
import NotRunning from './NotRunning.vue'
import Turns from './Turns.vue'
import Seats from './Seats.vue'
import Result from './Result.vue'
import Interject from './Interject.vue'
import { computed, reactive, ref, watch } from 'vue'
import { quotable } from '../bringing'
import { linkStoppedWords, local, noPostWords } from '../networks'
import { cameOf, type Asked } from '../posting'
import Outbox from './Outbox.vue'
import OutsideAlert from './OutsideAlert.vue'
import Place from './Place.vue'
import RoomNotes from './RoomNotes.vue'
const props = defineProps<{ room: string; network: string; onStartRadio?: () => unknown }>()
const emit = defineEmits<{ log: [] }>()
const words = useRadioWords()
const transport = radioTransport.useBackend()
const { panel, messages, outbox, own, here, result, title, created, loading, error, conversationError, now, groups, cycle, place, networks, note } = usePanel(transport, props.room, () => words.person, props.network)
const linkCounts = useSharedLink(transport, () => place.value, now)
/** Why the person can't write here, or null when they can. */
const noPost = computed(() => props.network === local ? null : noPostWords(networks.value.find(item => item.id === props.network) ?? null) ?? (linkCounts.value === false ? linkStoppedWords(place.value, networks.value) : null))
/** What the person writes to the seats, and the post Radio asks them about. Kept and sent from here, since the box goes away while a read fails. */
const text = ref('')
const asked = ref<Asked | null>(null)
function written(body: string): void {
  asked.value = null
  if (text.value === body) text.value = ''
}
const post = reactive(usePost(transport, () => ({ id: props.room, network: props.network }), () => networks.value, () => words.person, text, event => {
  if (event.outcome === 'asked') asked.value = event
  else written(event.body)
  void cycle()
}))
watch([messages, outbox], () => {
  if (asked.value === null) return
  const came = cameOf(asked.value, { messages: messages.value, outbox: outbox.value }, here(props.network, networks.value))
  if (came === 'arrived') written(asked.value.body)
  else if (came === 'unreachable') asked.value.gaveUp = true
})
/** Whether the dialog that brings the result into another room is open. */
const bringing = ref(false)
</script>

<template>
  <NotRunning v-if="error" :error="error" :what="words.deliberations" :heading="`This ${words.deliberation.toLowerCase()} can't be shown`" :description="`${words.deliberations} are saved, but no seat can take a turn until Radio starts again.`" :on-start-radio="onStartRadio" @log="emit('log')" />
  <div v-else-if="loading" class="card"><div class="card-body text-secondary">Loading {{ words.deliberation.toLowerCase() }}…</div></div>
  <div v-else-if="panel" class="row row-cards">
    <div class="col-12 col-lg-8">
      <OutsideAlert :room="place" :networks="networks" />
      <div class="card">
        <div class="card-header">
          <div>
            <h3 class="card-title">{{ title }}</h3>
            <div class="text-secondary small">{{ words.deliberation }} · {{ panel.kind === 'list' ? (panel.n === undefined ? 'a list' : `a list of ${panel.n}`) : panel.kind === 'text' ? 'a text' : panel.kind }}<template v-if="created !== null"> · started {{ formatWhen(created, now) }}</template></div>
            <div v-if="network !== local" class="text-secondary small"><Place :room="place" :networks="networks" /></div>
          </div>
          <div class="card-actions">
            <TStatus v-if="panelOpen(panel)" color="green" dot animated>Round {{ panel.round + 1 }}</TStatus>
            <span v-else class="badge" :class="panel.outcome === 'agreed' ? 'bg-green-lt' : panel.outcome === 'deadlock' ? 'bg-orange-lt' : 'bg-secondary-lt'">{{ outcomeWords(panel) }}</span>
          </div>
        </div>
        <div class="card-body">
          <div v-if="conversationError" class="alert alert-danger" role="alert">{{ conversationError }}</div>
          <RoomNotes :note="note" :network="network" :networks="networks" />
          <p v-if="!messages.length" class="text-secondary">No turns yet.</p>
          <Turns v-else :groups="groups" :now="now" :room="place" :networks="networks" />
          <div v-if="outbox.length" class="chat mt-3"><div class="chat-bubbles"><Outbox :entries="outbox" :now="now" /></div></div>
        </div>
        <div v-if="noPost !== null" class="card-footer text-secondary small text-break">{{ noPost }}</div>
        <Interject v-else-if="panelOpen(panel) || text !== ''" v-model:text="text" :post="post" :asked="asked" :open="panelOpen(panel)" :place="place" :networks="networks" :own="own.get(network)" />
      </div>
    </div>
    <div class="col-12 col-lg-4"><Seats :panel="panel" :now="now" /><Result :panel="panel" :result="result" :quotable="quotable(place)" @bring="bringing = true" /></div>
  </div>
  <BringIn v-if="bringing && panel" :from="{ id: room, title, ...place }" :networks="networks" :now="now" :result="{ result }" @closed="bringing = false" />
</template>
