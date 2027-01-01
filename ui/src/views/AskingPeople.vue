<script setup lang="ts">
import { computed, onMounted, onUnmounted, ref } from 'vue'
import { IconUserPlus } from '@tabler/icons-vue'
import { letIn, readAsking, refuseToLetIn, type Asking } from '../asking'
import { apart } from '../networks'
import { inQuotes } from '../quotes'
import { standingWords } from '../standing'
import { radioTransport, type RadioError } from '../transport'
import AskTwice from './AskTwice.vue'
import ParticipantBadges from './ParticipantBadges.vue'
/** Those who asked to join with a code made on this computer, for the person here to answer. */
const props = defineProps<{ network: string; label: string; /** Whether everyone in it has Work together on. */ worksTogether: boolean; /** Whether this computer lets others in. If not, it can still say no. */ admits: boolean }>()
const emit = defineEmits<{ /** Somebody is in now, or may be. */ changed: [] }>()
const transport = radioTransport.useBackend()
const each = 10_000
const asking = ref<Asking[]>([])
const showRefused = ref(false)
const refused = computed(() => asking.value.filter(one => one.refused).length)
const rows = computed(() => showRefused.value ? asking.value : asking.value.filter(one => !one.refused))
const error = ref<string | null>(null)
/** The one Radio is refusing now, and the one it didn't refuse, with why. */
const refusing = ref<string | null>(null)
const kept = ref<{ key: string; why: string } | null>(null)
let timer: ReturnType<typeof setTimeout> | undefined
let stopped = false
let reads = 0
async function read(): Promise<void> {
  clearTimeout(timer)
  const own = ++reads
  try {
    const list = await readAsking(transport, props.network)
    // An answer from before the person's own may be wrong by now.
    if (stopped || own !== reads) return
    asking.value = list; error.value = null
  } catch (reason) { if (!stopped && own === reads) error.value = (reason as RadioError).message }
  if (!stopped && own === reads) timer = setTimeout(read, each)
}
async function take(act: typeof letIn, key: string): Promise<string | null> {
  try {
    await act(transport, props.network, key)
    return null
  } catch (reason) { return standingWords(reason, apart(props.label)) } finally {
    await read()
    if (act === letIn) emit('changed')
  }
}
async function refuse(key: string): Promise<void> {
  if (refusing.value !== null) return
  refusing.value = key; kept.value = null
  const why = await take(refuseToLetIn, key)
  if (why !== null) kept.value = { key, why }
  refusing.value = null
}
const yes = ({ participant }: Asking) => participant.name === undefined ? 'Let this computer in' : `Let ${inQuotes(participant.name)} in`
onMounted(read)
onUnmounted(() => { stopped = true; clearTimeout(timer) })
</script>

<template>
  <div v-if="error" class="alert alert-danger m-3" role="alert">Who waits to be let in can't be shown: {{ error }}</div>
  <div v-if="asking.length" class="list-group list-group-flush border-bottom">
    <div v-for="one in rows" :key="one.key" class="asking list-group-item">
      <div class="row g-2">
        <div class="col-auto"><span class="avatar avatar-sm" :class="one.refused ? 'bg-secondary-lt' : 'bg-azure-lt'"><IconUserPlus class="icon" /></span></div>
        <div class="col">
          <div class="text-break"><bdi v-if="one.participant.name !== undefined" class="fw-bold">{{ inQuotes(one.participant.name) }}</bdi><span v-else class="text-secondary">no name</span></div>
          <ParticipantBadges class="mt-1" :participant="one.participant" />
          <div class="text-secondary small mt-1"><template v-if="one.refused">Refused here. Their Radio is told so when it next asks. Somebody else who lets people in can still let them in.</template><template v-else-if="admits">Waiting to be let in, with a code made on this computer.</template><template v-else>Asked with a code made on this computer, and this computer can't let them in. Refuse them, so that they hear it, and have somebody who lets people in make them a code.</template></div>
          <div class="btn-list mt-2">
            <!-- By the name too: one that changes while the question is open is another question. -->
            <AskTwice v-if="admits" :key="one.participant.name ?? ''" :label="one.refused ? 'Let in after all' : 'Let in'" :yes="yes(one)" :primary="!one.refused" :act="() => take(letIn, one.key)">
              <!-- A Radio keeps one key for each network it asks to join, so a refusal here follows the person to any new code from here. So never refuse one to find out whose it is. A new code adds an ask only for a key that never asked here, and the list has no times: only the fingerprint tells which one is new. -->
              <template v-if="one.refused">Do it only if you know that this one is theirs and was refused by mistake. Whoever is refused here stays refused with a new code from this computer too. If you aren't sure, have somebody else who lets people in make them a code. </template>
              <template v-else>
                Ask them first, in a call or another way you trust, whether Radio says on their screen that they wait to be let in, and {{ one.participant.name === undefined ? 'whether they gave no name' : 'which name they gave, letter for letter' }}. Somebody else who got hold of the code can ask under the same name, and nothing here proves yet whose an ask is.
                <template v-if="asking.length - refused > 1">More than one computer waits here, and names can look or sound the same. </template>
                If Radio refused them, or you aren't sure, let nobody in yet:
                <span class="unsure d-block my-2">
                  <span class="d-block">1. Cancel the codes that still work, under <strong>Invite code</strong>. Wait ten seconds, then note the fingerprint of each one that waits here.</span>
                  <span class="d-block">2. Make a new code for one person, send it another way, and have them join with it. If their screen still waits, they press <strong>Stop asking</strong> first.</span>
                  <span class="d-block">3. If one with a fingerprint you haven't noted asks here then, only that one is theirs, as long as nobody else got the new code.</span>
                  <span class="d-block">4. Once their screen says again that they wait, give this list half a minute. While it can't be read, let nobody in. If no new fingerprint has come by then, theirs is one you noted. If only one waits here, it is that one. Otherwise have somebody else who lets people in make them a code.</span>
                </span>
              </template>
              Once you let them in, everyone in <bdi>{{ label }}</bdi> has them in the network.<template v-if="worksTogether">{{ ' ' }}<strong>Work together</strong> stops there until everyone turns it on again.</template>
              <template v-if="one.refused"> Once their Radio has heard the refusal it asks no more: tell them to join again with the same code and the same name.</template>
              <template v-else> They hear it when their screen next asks, within 15 minutes while it is open; <strong>Ask again now</strong> there is quicker.</template>
            </AskTwice>
            <button v-if="!one.refused" type="button" class="btn btn-sm" :disabled="refusing !== null" @click="refuse(one.key)">Refuse</button>
          </div>
          <div v-if="kept?.key === one.key" class="invalid-feedback d-block text-break" role="alert">{{ kept.why }}</div>
        </div>
      </div>
    </div>
    <div v-if="refused" class="list-group-item"><button type="button" class="btn btn-sm" :aria-expanded="showRefused" @click="showRefused = !showRefused">{{ showRefused ? 'Hide' : 'Show' }} the {{ refused === 1 ? 'one' : refused.toLocaleString('en') }} refused here</button><div class="text-secondary small mt-1">A refusal holds for one key. Somebody can ask again with another, under any name, while a code still works. Cancel the code<template v-if="admits"> under <strong>Invite code</strong></template> to stop that.</div></div>
  </div>
</template>
