<script setup lang="ts">
import { computed, ref, watch } from 'vue'
import { IconDeviceDesktop, IconTicket } from '@tabler/icons-vue'
import { takeBackVouch, vouchFor } from '../asking'
import { apart, type Network, type Person } from '../networks'
import { inQuotes } from '../quotes'
import { standingWords } from '../standing'
import { radioTransport } from '../transport'
import { useRadioWords } from '../words'
import AskingPeople from './AskingPeople.vue'
import AskTwice from './AskTwice.vue'
import InviteCode from './InviteCode.vue'
import ParticipantBadges from './ParticipantBadges.vue'
const props = defineProps<{ network: Network; label: string; people?: Person[]; more: boolean; error: string | null }>()
const emit = defineEmits<{ /** Who is in it, or who vouches for whom, changed or may have. */ changed: [] }>()
const words = useRadioWords()
const transport = radioTransport.useBackend()
const each = 50
const most = ref(each)
const rows = computed(() => props.people?.slice(0, most.value) ?? [])
const inviting = ref(false)
/** What Radio last said. It leaves this out when it can't tell just now, and then a code on screen, which it shows only once, would go. */
const admits = ref(props.network.admits)
watch(() => props.network.admits, said => {
  if (said !== undefined) admits.value = said
  // Else the form would come back by itself with the role, and take the keyboard.
  if (said === false) inviting.value = false
})
/** The one whose vouch Radio is taking back now, and the one whose it didn't, with why. */
const taking = ref<string | null>(null)
const kept = ref<{ key: string; why: string } | null>(null)
async function take(act: () => Promise<void>): Promise<string | null> {
  try {
    await act()
    return null
  } catch (reason) { return standingWords(reason, apart(props.label)) } finally { emit('changed') }
}
async function takeBack(key: string): Promise<void> {
  if (taking.value !== null) return
  taking.value = key; kept.value = null
  const why = await take(() => takeBackVouch(transport, props.network.id, key))
  if (why !== null) kept.value = { key, why }
  taking.value = null
}
</script>

<template>
  <div class="card">
    <div class="card-header"><h3 class="card-title">People</h3><div v-if="admits && !inviting" class="card-actions"><button type="button" class="btn btn-sm" @click="inviting = true"><IconTicket class="icon me-1" />Invite code</button></div></div>
    <InviteCode v-if="admits && inviting" admits :network="network.id" :label="label" @close="inviting = false" />
    <div v-if="admits === false" class="card-body border-bottom text-secondary small">Only the founder of <bdi>{{ label }}</bdi>, and whoever the founder chose for it, can invite people and let them in.</div>
    <InviteCode v-if="admits === false" :admits="false" :network="network.id" :label="label" />
    <!-- Radio lets any computer refuse who asked here, and cancel its own codes. Letting in is another matter. -->
    <AskingPeople v-if="admits !== undefined" :admits="admits" :network="network.id" :label="label" :works-together="network.worksTogether" @changed="emit('changed')" />
    <div v-if="admits === undefined" class="card-body border-bottom text-secondary small">Radio doesn't say whether this computer lets people into <bdi>{{ label }}</bdi>. An older Radio never does: there, use <code>radio network code create</code> in a terminal.</div>
    <div v-if="error" class="alert alert-danger m-3" role="alert">People can't be shown: {{ error }}</div>
    <div v-if="people" class="list-group list-group-flush">
      <!-- Each is one computer by its key there. The names are other people's own words, so they stand in quotes, apart from Radio's. -->
      <div v-for="person in rows" :key="person.key" class="list-group-item">
        <div class="row align-items-center g-2">
          <div class="col-auto"><span class="avatar avatar-sm bg-secondary-lt"><IconDeviceDesktop class="icon" /></span></div>
          <div class="col">
            <div class="text-break"><bdi v-if="person.participant.name !== undefined" class="fw-bold">{{ inQuotes(person.participant.name) }}</bdi><span v-else class="text-secondary">no name</span>{{ ' ' }}<span v-if="person.own" class="text-secondary">{{ words.thisComputer }}</span></div>
            <ParticipantBadges class="mt-1" :participant="person.participant" />
          </div>
          <template v-if="admits && !person.own">
            <div v-if="person.vouchedHere" class="col-auto"><button type="button" class="btn btn-sm" title="Take back this computer's word for the name" :disabled="taking !== null" @click="takeBack(person.key)">Take back</button></div>
            <!-- By the name too: one that changes while the question is open is another question. -->
            <div v-else-if="person.participant.name !== undefined && !person.participant.vouched" :key="person.participant.name" class="col-auto mw-100">
              <AskTwice label="Vouch" :yes="`Vouch for ${inQuotes(person.participant.name)}`" :act="() => take(() => vouchFor(transport, network.id, person.key, person.participant.name!))">
                Everyone in <bdi>{{ label }}</bdi> then sees this name as vouched for. Do it only once you know that this computer is theirs: have them read out the fingerprint under <strong>How you appear</strong> on their own page for this network, in a call or in person, and compare all of it. If they change their name, it counts for nothing.
              </AskTwice>
            </div>
          </template>
          <div v-if="kept?.key === person.key" class="col-12 invalid-feedback d-block text-break" role="alert">{{ kept.why }}</div>
        </div>
      </div>
      <div v-if="!people.length" class="list-group-item text-secondary">Nobody yet.</div>
      <div v-if="people.length > most" class="list-group-item"><button type="button" class="btn btn-sm w-100" @click="most += each">Show more of {{ people.length.toLocaleString('en') }}</button></div>
    </div>
    <div v-else-if="!error" class="card-body text-secondary">Loading people…</div>
    <div v-if="people && more" class="card-footer text-secondary small">Radio may have more here than this screen reads.</div>
  </div>
</template>
