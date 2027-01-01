<script setup lang="ts">
import { computed, ref, watch } from 'vue'
import { TStatus } from 'tabler-vue'
import { IconAffiliate, IconDeviceDesktop, IconPlugConnected, IconPlus, IconServer } from '@tabler/icons-vue'
import { radioTransport, type Computer } from '../transport'
import { useRadioWords } from '../words'
import { formatWhen } from '../when'
import { useComputers } from './useComputers'
import NotRunning from './NotRunning.vue'
import PairingCode from './PairingCode.vue'
import ScopeBadge from './ScopeBadge.vue'
import FilesReceived from './FilesReceived.vue'
const props = defineProps<{ apps: string[]; /** Whether this is a shared computer. Each of the others says so itself. */ shared?: boolean; /** Whether this computer is in no network at all. */ nowhere?: boolean; onStartRadio?: () => unknown }>()
const emit = defineEmits<{ changed: []; log: []; openStart: []; openJoin: [] }>()
const words = useRadioWords()
const thisComputer = computed(() => words.thisComputer.charAt(0).toUpperCase() + words.thisComputer.slice(1))
const { computers, alone, name, error, alert, warning, busy, confirming, now, files, filesError, act } = useComputers(radioTransport.useBackend(), () => props.apps, () => emit('changed'))
const pairing = ref(false)
const pairingBusy = ref(false)
const pairingKey = ref(0)
function add(): void { pairing.value = true; pairingBusy.value = true; pairingKey.value++ }
// Radio forgets its codes with the network, and the header counts these computers too.
watch(alone, () => { if (alone.value) { pairing.value = false; pairingBusy.value = false } emit('changed') })
const statuses = {
  pending: { color: 'yellow', text: 'Asking to join', actions: ['Accept', 'Refuse'] },
  blocked: { color: 'red', text: 'Blocked', actions: ['Accept'] },
  removed: { color: 'secondary', text: 'Removed', actions: [] },
  left: { color: 'secondary', text: 'Left', actions: [] },
  unknown: { color: 'secondary', text: 'Unknown', actions: [] },
} as const
function status(computer: Computer) {
  if (computer.state === 'accepted') return { color: 'green' as const, text: computer.trusted ? 'Trusted' : 'Accepted', actions: computer.trusted ? ['Block', 'Remove'] : ['Trust', 'Block', 'Remove'] }
  return Object.hasOwn(statuses, computer.state) ? statuses[computer.state as keyof typeof statuses] : statuses.unknown
}
function lastSeen(computer: Computer): string {
  if (computer.lastSeen === null) return '—'
  return now.value - computer.lastSeen <= 30 ? 'now' : formatWhen(computer.lastSeen, now.value)
}
function inviterName(id: string): string {
  return computers.value?.find(computer => computer.id === id)?.name ?? `${id.slice(0, 12)}…`
}
function action(computer: Computer, label: string): void {
  if (label === 'Remove') { confirming.value = computer.id; return }
  void act(computer, label === 'Trust' ? 'computer_trust' : label === 'Accept' ? 'computer_accept' : 'computer_block')
}
</script>

<template>
  <NotRunning v-if="computers === null && error" :error="error" what="Computers" description="Your computers are saved, but none can connect until Radio starts again." :on-start-radio="onStartRadio" @log="emit('log')" />
  <div v-else class="row row-cards">
    <!-- Above the list, since the networks stand beside it. -->
    <div v-if="pairing" class="col-12 pairing"><PairingCode :key="pairingKey" @busy="pairingBusy = $event" @close="pairing = false; pairingBusy = false" /></div>
    <div class="col-12">
      <div v-if="nowhere && alone" class="card">
        <div v-if="alert" class="alert alert-danger m-3" role="alert">{{ alert }}</div>
        <div class="card-body"><div class="empty">
        <div class="empty-icon"><IconAffiliate class="icon" /></div>
        <p class="empty-title">This computer is in no network yet</p>
        <p class="empty-subtitle text-secondary">A network lets rooms go from one computer to another. Start one here, or join one with a code from somebody who is in it.</p>
        <div class="empty-action btn-list justify-content-center">
          <button type="button" class="btn btn-primary" @click="emit('openStart')"><IconPlus class="icon me-1" />Start a network</button>
          <button type="button" class="btn" @click="emit('openJoin')"><IconPlugConnected class="icon me-1" />Join a network</button>
        </div>
      </div></div></div>
      <div v-else class="card">
        <div class="card-header"><h3 class="card-title">Your computers</h3><ScopeBadge v-if="!alone" scope="personal" class="ms-2" /><div class="card-actions">
          <button type="button" class="btn btn-primary btn-sm" :disabled="computers === null || alone || pairingBusy" @click="add"><IconPlus class="icon me-1" />Add a computer</button>
        </div></div>
        <div v-if="alert" :class="warning ? 'alert alert-warning m-3' : 'alert alert-danger m-3'" role="alert">{{ alert }}</div>
        <div v-if="computers === null" class="card-body text-secondary">Loading computers…</div>
        <div v-else class="table-responsive"><table class="table table-vcenter card-table">
          <thead><tr><th>Computer</th><th>Status</th><th>Last seen</th><th class="w-1"></th></tr></thead>
          <tbody>
            <tr><td><IconDeviceDesktop class="icon me-2" /><template v-if="name !== null">{{ name }} <span class="badge bg-secondary-lt ms-1">{{ words.thisComputer }}</span></template><template v-else>{{ thisComputer }}</template><span v-if="shared" class="badge bg-cyan-lt ms-1"><IconServer class="icon me-1" />shared computer</span></td><td><TStatus color="green" dot>Online</TStatus></td><td class="text-secondary">now</td><td></td></tr>
            <tr v-for="computer in computers" :key="computer.id">
              <td><IconDeviceDesktop class="icon me-2" /><span :title="computer.name === null ? computer.id : undefined">{{ computer.name ?? `${computer.id.slice(0, 12)}…` }}</span> <span v-if="computer.shared" class="badge bg-cyan-lt ms-1"><IconServer class="icon me-1" />shared computer</span><div v-if="computer.state === 'pending'" class="text-secondary small">Key {{ computer.id.slice(0, 12) }}…<template v-if="computer.invitedBy"> · invited by {{ inviterName(computer.invitedBy) }}</template></div></td>
              <td><TStatus :color="status(computer).color" dot class="text-nowrap">{{ status(computer).text }}</TStatus></td>
              <td class="text-secondary">{{ lastSeen(computer) }}</td>
              <td><div class="btn-list flex-nowrap">
                <template v-if="confirming === computer.id">
                  <button type="button" class="btn btn-danger btn-sm" :disabled="busy" @click="act(computer, 'computer_remove')">Remove from every computer</button>
                  <button type="button" class="btn btn-sm" :disabled="busy" @click="confirming = null">Keep</button>
                </template>
                <template v-else><button v-for="label in status(computer).actions" :key="label" type="button" :class="computer.state === 'pending' && label === 'Accept' ? 'btn btn-primary btn-sm' : 'btn btn-sm'" :disabled="busy" @click="action(computer, label)">{{ label }}</button></template>
              </div></td>
            </tr>
            <tr v-if="!computers.length"><td colspan="4" class="text-secondary">
              <template v-if="alone">
                <div>This computer is in no network of yours, so no other computer can be added here.</div>
                <div v-if="shared" class="mt-1">A shared computer, such as a home server, starts no network of its own. It joins other people's.</div>
                <div v-else class="mt-1">To start one for your own computers, choose <strong>Start</strong> above the list of networks.</div>
              </template>
              <template v-else>No other computers yet. Add one with a code.</template>
            </td></tr>
          </tbody>
        </table></div>
        <div v-if="shared" class="card-footer text-secondary small">A shared computer, such as a home server, has nobody at it. It can also be in other people's own networks and in internal ones. It keeps each one apart and never passes anything between them.</div>
      </div>
      <FilesReceived v-if="!nowhere || !alone || files.length > 0 || filesError !== null" :files="files" :error="filesError" :now="now" />
    </div>
  </div>
</template>
