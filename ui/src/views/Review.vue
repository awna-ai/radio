<script setup lang="ts">
import { computed, onMounted, onUnmounted, ref, useId, watch } from 'vue'
import { IconArrowNarrowRight, IconCheck, IconShieldSearch, IconShieldX } from '@tabler/icons-vue'
import { askApprove, askDecline, heldKind, heldTitle, opensRoom, originLabel, tooLong, type BoundMember, type HeldWrite, type LeakCheck, type LeakCheckPlace } from '../held'
import { apart, local, networkLabel, type Network } from '../networks'
import { authorLabel } from '../people'
import type { Participant } from '../quotes'
import { refusalWords } from '../refusals'
import { radioTransport, RadioError } from '../transport'
import { useRadioWords } from '../words'
import AskedNote from './AskedNote.vue'
import Place from './Place.vue'
import PostAs from './PostAs.vue'
import ScopeBadge from './ScopeBadge.vue'
import type { AskedStep } from './useReview'
const props = defineProps<{
  held: HeldWrite
  rooms: { key: string; title: string }[]
  networks: Network[]
  /** This computer in the network it goes to, where Radio says. */
  own?: Participant
  members: readonly BoundMember[]
  now: number
  /** What Radio was asked to do with it, or undefined. */
  asked?: AskedStep
  onLeakCheck?: (text: string, to: LeakCheckPlace) => unknown
  /** Called even once the person has turned to something else. */
  onAsked: (id: string, step: AskedStep) => void
}>()
/** The text as the person has it, kept by the view. */
const text = defineModel<string>('text', { required: true })
/** Who posts it, by `posterKey`, or null for the person. Kept by the view too. */
const poster = defineModel<string | null>('poster', { required: true })
const transport = radioTransport.useBackend()
const words = useRadioWords()
const textId = useId()
const card = ref<HTMLElement | null>(null)
/** What runs now: the app's leak check, which the person can still leave, or an ask that Radio has. */
const busy = ref<'check' | 'ask' | null>(null)
/** Moves on when the person declines or turns to something else, so that an approval whose check still runs then asks nothing. */
let run = 0
/** How long the app's leak check may take. */
const checkTime = 60_000
const error = ref<string | null>(null)
/** The edited text the app's leak check flagged, which goes only once the person approves that very text again. */
const flagged = ref<string | null>(null)
const place = computed(() => ({ network: props.held.network, scope: props.networks.find(item => item.id === props.held.network)?.scope ?? 'unknown', sharedWith: props.held.sharedWith }))
const to = computed(() => networkLabel(props.held.network, props.networks))
const from = computed(() => props.held.draftedFrom)
const edited = computed(() => text.value !== props.held.body)
const long = computed(() => edited.value ? tooLong(props.held, text.value) : null)
const expired = computed(() => props.held.expiresAt !== undefined && props.held.expiresAt <= props.now)
const asSeat = computed(() => props.held.kind === 'turn')
const posters = computed(() => props.members.filter(item => item.network === props.held.network || item.network === props.held.sharedWith))
function posterKey(item: BoundMember): string { return JSON.stringify([item.kind, item.name, item.network]) }
const chosen = computed(() => posters.value.find(item => posterKey(item) === poster.value) ?? null)
/** The app no longer has the member the person picked. Nobody takes their place until the person picks again. */
const gone = computed(() => poster.value !== null && chosen.value === null)
const disabled = computed(() => busy.value !== null || gone.value || expired.value || long.value !== null || !text.value.trim())
const waits = computed(() => props.asked !== undefined && (props.asked.step === 'decline' || (props.asked.text === text.value && props.asked.poster === poster.value)))
watch(text, () => { error.value = null; flagged.value = null })
onMounted(() => card.value?.focus())
onUnmounted(() => { run++ })

/** What the app's own check says of the person's text, or null when it gives no answer in time. */
async function check(body: string): Promise<LeakCheck | null> {
  const { room: id, network, sharedWith, draftedFrom } = props.held
  let timer: ReturnType<typeof setTimeout> | undefined
  try {
    const word = await Promise.race([
      props.onLeakCheck?.(body, { id, network, ...(sharedWith === undefined ? {} : { sharedWith }), ...(draftedFrom === undefined ? {} : { draftedFrom }) }),
      new Promise(resolve => { timer = setTimeout(resolve, checkTime) }),
    ])
    return word === 'passed' || word === 'flagged' ? word : null
  } catch { return null } finally { clearTimeout(timer) }
}
async function ask(step: AskedStep, send: () => Promise<void>): Promise<void> {
  const { id } = props.held
  try {
    await send()
    props.onAsked(id, step)
  } catch (reason) {
    error.value = reason instanceof RadioError && reason.kind === 'unreachable'
      ? "Radio isn't reachable, so nothing was asked or sent."
      : reason instanceof RadioError && reason.kind === 'unreadable'
        ? "Radio's answer couldn't be read; see whether this still waits before trying again."
        : (reason as Error).message === "this computer cannot show Radio's confirmation"
          ? "Radio can't ask you on this computer, so this can be neither sent nor declined from here."
          : refusalWords((reason as Error).message, apart(to.value))
  }
}
async function approve(): Promise<void> {
  if (disabled.value) return
  const mine = ++run
  busy.value = 'check'
  error.value = null
  const { id } = props.held
  const picked = poster.value
  const body = text.value
  const as = opensRoom(props.held) || asSeat.value ? undefined : chosen.value ?? { kind: 'human', name: words.person }
  try {
    let leakCheck: LeakCheck | null = null
    if (edited.value) {
      leakCheck = flagged.value === body ? 'flagged' : await check(body)
      // The app can take the picked member back meanwhile.
      if (mine !== run || gone.value) return
      if (leakCheck === null) { error.value = "The leak check couldn't be run, so nothing was asked or sent."; return }
      if (leakCheck === 'flagged' && flagged.value !== body) { flagged.value = body; return }
    }
    busy.value = 'ask'
    await ask({ step: 'approve', text: body, poster: picked }, () => askApprove(transport, id, { as, ...(leakCheck === null ? {} : { edited: { body, leakCheck } }) }))
  } finally { if (mine === run) busy.value = null }
}
async function decline(): Promise<void> {
  if (busy.value === 'ask') return
  run++
  busy.value = 'ask'
  error.value = null
  const { id } = props.held
  try { await ask({ step: 'decline', text: text.value, poster: poster.value }, () => askDecline(transport, id)) } finally { busy.value = null }
}
</script>

<template>
  <div ref="card" class="card mb-3" data-review tabindex="-1" role="region" aria-label="Review before it goes">
    <div class="card-header"><h3 class="card-title text-break">Review before it goes to <bdi>{{ to }}</bdi></h3></div>
    <div class="card-body">
      <div class="d-flex flex-wrap gap-2 align-items-center mb-3 small">
        <template v-if="from !== undefined">
          <ScopeBadge v-if="from !== local" :scope="networks.find(item => item.id === from)?.scope ?? 'unknown'" />
          <span>From <bdi>{{ originLabel(from, networks) }}</bdi></span>
          <IconArrowNarrowRight class="icon text-secondary" />
        </template>
        <span class="text-break">{{ heldKind(held, words.deliberation) }}<template v-if="!opensRoom(held)"> in <bdi class="fw-bold">{{ heldTitle(held, rooms) }}</bdi></template></span>
        <span><Place :room="place" :networks="networks" /></span>
      </div>
      <p v-if="from === undefined" class="small text-secondary">The app didn't say which of your networks this was drafted from.</p>
      <div v-if="held.key !== undefined" class="small mb-2">Under the key <bdi class="fw-bold">{{ held.key }}</bdi><template v-if="held.expiresAt !== undefined">, until {{ new Date(held.expiresAt * 1000).toLocaleString() }}</template>.</div>
      <div v-if="held.convene" class="small mb-2 text-break">
        {{ held.convene.kind === 'list' ? `A list${held.convene.n === undefined ? '' : ` of ${held.convene.n}`}` : 'One text' }}, by <bdi>{{ held.convene.seats.map(seat => authorLabel(seat, words.person)).join(', ') }}</bdi><template v-if="held.convene.timeBox !== undefined">, within {{ held.convene.timeBox }}</template>.
      </div>
      <label class="form-label text-break" :for="textId">Drafted by <bdi>{{ authorLabel(held.author, words.person) }}</bdi>. {{ onLeakCheck ? 'Edit it as you like.' : edited ? '' : 'This is the exact text.' }}</label>
      <textarea :id="textId" v-model="text" class="form-control mb-2" rows="6" :readonly="busy !== null || (!onLeakCheck && !edited)" />
      <div v-if="long !== null" class="form-hint text-danger mb-2">{{ long }}</div>
      <div v-if="flagged !== null" class="alert alert-danger" role="alert"><IconShieldX class="icon alert-icon me-1" />Leak check: it found something in your text. Change it, or approve it anyway if you're sure it may go.</div>
      <p v-else-if="edited" class="small text-secondary">{{ onLeakCheck ? 'The app checks your text for leaks before it goes.' : "The app can't check your text for leaks now, so it can't go. Put the drafted text back to approve that." }}</p>
      <p v-else-if="held.leakCheck === 'passed'" class="small text-secondary">The app that sent it says its leak check found nothing.</p>
      <div v-else-if="held.leakCheck === 'flagged'" class="alert alert-danger" role="alert"><IconShieldX class="icon alert-icon me-1" />Leak check: it found something in this text that may be private. {{ onLeakCheck ? 'Edit it or decline it' : 'Decline it' }}, unless you're sure it may go.</div>
      <div v-else class="alert alert-warning" role="alert"><IconShieldSearch class="icon alert-icon me-1" />No leak check ran on this, so read it with care.</div>
      <div v-if="expired" class="alert alert-warning" role="alert">This status line has run out, so Radio won't send it. Decline it.</div>
      <div v-if="opensRoom(held)" class="small text-secondary">This computer opens it once you approve. Radio asks you first, in its own alert.</div>
      <div v-else-if="asSeat" class="small text-secondary">It goes as the turn of <bdi>{{ authorLabel(held.author, words.person) }}</bdi>. Radio asks you first, in its own alert.</div>
      <template v-else>
        <template v-if="posters.length || gone">
          <div class="form-label">Who posts it</div>
          <div class="form-selectgroup mb-1">
            <label class="form-selectgroup-item"><input v-model="poster" type="radio" :name="`${textId}-poster`" :value="null" :disabled="busy !== null" class="form-selectgroup-input"><span class="form-selectgroup-label">You</span></label>
            <label v-for="item in posters" :key="posterKey(item)" class="form-selectgroup-item"><input v-model="poster" type="radio" :name="`${textId}-poster`" :value="posterKey(item)" :disabled="busy !== null" class="form-selectgroup-input"><span class="form-selectgroup-label"><bdi>{{ authorLabel(item, words.person) }}</bdi></span></label>
          </div>
        </template>
        <div class="small text-secondary text-break">
          <span v-if="gone" class="text-danger">The member you picked can't post there any more. Pick who posts it.</span>
          <PostAs v-else-if="chosen === null" :room="place" :networks="networks" :own="own" />
          <template v-else>Radio asks you first, in its own alert.<template v-if="held.sharedWith !== undefined">{{ ' ' }}People in <bdi>{{ networkLabel(held.sharedWith, networks) }}</bdi> read it too.</template></template>
        </div>
      </template>
    </div>
    <div class="card-footer">
      <div class="btn-list justify-content-end">
        <button type="button" class="btn" :disabled="busy === 'ask'" @click="decline">Decline</button>
        <button type="button" class="btn btn-primary" :disabled="disabled" @click="approve"><IconCheck class="icon me-1" />{{ flagged !== null ? 'Approve it anyway' : opensRoom(held) ? 'Approve and open' : 'Approve and post' }}</button>
      </div>
      <AskedNote v-if="waits">{{ asked?.step === 'decline' ? 'It keeps waiting here until you choose Decline there.' : 'Nothing goes until you choose Approve there.' }} If you did and it still waits here, Status and log says why.</AskedNote>
      <div v-else-if="asked" class="alert alert-info mt-2 mb-0" role="status">Radio may still ask you in its own alert about this as it was before you changed it. Choose Cancel there before you go on here.</div>
      <div v-if="error" class="invalid-feedback d-block text-break">{{ error }}</div>
    </div>
  </div>
</template>
