<script setup lang="ts">
import { computed } from 'vue'
import { IconBuilding, IconKey, IconLink, IconLock, IconPlugConnected, IconPlus, IconWorld } from '@tabler/icons-vue'
import { countWords, networkLabel, type Network } from '../networks'
import type { KeyFile } from '../starting'
import type { Computer } from '../transport'
import type { Join } from './useJoin'
import type { NetworkDetail } from './useNetworks'
import ScopeBadge from './ScopeBadge.vue'
import WorksTogether from './WorksTogether.vue'
const props = defineProps<{ networks: Network[]; personal: Network | null; others: Network[]; computers: Computer[] | null; details: Map<string, NetworkDetail>; selected: string | null; loading: boolean; error: string | null; /** What there is to say of a join under way. */ join: Join['news']; /** The recovery keys the person hasn't saved yet. */ keys: KeyFile[]; /** Whether this computer is a shared one, which starts no network. */ sharedComputer: boolean }>()
const emit = defineEmits<{ select: [id: string | null]; openStart: []; openJoin: [] }>()
const icons = { personal: { icon: IconLock, tone: 'bg-green-lt' }, internal: { icon: IconBuilding, tone: 'bg-azure-lt' } } as const
function look(scope: string) { return Object.hasOwn(icons, scope) ? icons[scope as keyof typeof icons] : { icon: IconWorld, tone: 'bg-orange-lt' } }
function linked(id: string): boolean { const detail = props.details.get(id); return detail?.linksError === null && (detail.links?.some(link => link.counts) ?? false) }
/** Whether another network's ask to link waits for this computer's answer. */
function askedToLink(id: string): boolean { const detail = props.details.get(id); return detail?.linksError === null && (detail.asks?.some(ask => !ask.own) ?? false) }
function keyToSave(id: string): boolean { return props.keys.some(file => file.id === id) }
function connects({ scope, direct }: Network): string[] { return scope === 'personal' ? ['Direct'] : direct ? ['Direct allowed'] : ['internal', 'external'].includes(scope) ? ['Relay only'] : [] }
const joins = { waiting: { tone: 'status-azure status-dot-animated', says: 'Waiting to be let in' }, joined: { tone: 'status-green', says: 'You joined a network' }, ended: { tone: 'status-red', says: 'The join ended' } } as const
interface Entry { id: string | null; label: string; scope: string; says: string[]; worksTogether: boolean; linked: boolean; asked: boolean; keyToSave: boolean }
const entries = computed(() => {
  // Always there, since a computer in no network yet starts or joins its first one from here.
  const own: Entry = { id: null, label: props.personal ? networkLabel(props.personal.id, props.networks) : 'Your computers', scope: props.personal ? 'personal' : '', worksTogether: false, linked: props.personal !== null && linked(props.personal.id), asked: props.personal !== null && askedToLink(props.personal.id), keyToSave: props.personal !== null && keyToSave(props.personal.id),
    says: props.personal ? [...(props.computers ? [countWords(props.computers.filter(computer => computer.state === 'accepted').length + 1)] : []), 'Direct'] : props.loading || props.error !== null ? [] : props.others.some(network => network.scope === 'personal') ? [] : ['No personal network yet'] }
  return [own, ...props.others.map((network): Entry => {
    const { id, scope } = network
    const detail = props.details.get(id)
    return { id, scope, label: networkLabel(id, props.networks), worksTogether: network.worksTogether, linked: linked(id), asked: askedToLink(id), keyToSave: keyToSave(id),
      says: network.state !== 'member' ? [network.state]
        : [...(detail?.people ? [countWords(detail.people.length, detail.more)] : []), ...connects(network)] }
  })]
})
</script>

<template>
  <div class="card network-list">
    <div class="card-header"><h3 class="card-title">Your networks</h3><div class="card-actions btn-list">
      <button v-if="!sharedComputer" type="button" class="btn btn-sm" @click="emit('openStart')"><IconPlus class="icon me-1" />Start</button>
      <button type="button" class="btn btn-sm" @click="emit('openJoin')"><template v-if="join"><span class="status-dot me-1" :class="joins[join].tone"></span>{{ joins[join].says }}</template><template v-else><IconPlugConnected class="icon me-1" />Join</template></button>
    </div></div>
    <div v-if="error" class="alert alert-danger m-3" role="alert">Your other networks can't be shown: {{ error }}</div>
    <div class="list-group list-group-flush">
      <button v-for="entry in entries" :key="entry.id ?? ''" type="button" class="list-group-item list-group-item-action"
              :class="{ active: entry.id === selected }" :aria-current="entry.id === selected ? 'true' : undefined" @click="emit('select', entry.id)">
        <div class="d-flex align-items-center gap-2">
          <span class="avatar avatar-sm flex-shrink-0" :class="look(entry.scope || 'personal').tone"><component :is="look(entry.scope || 'personal').icon" class="icon" /></span>
          <div class="flex-fill overflow-hidden">
            <div class="fw-bold text-truncate"><bdi>{{ entry.label }}</bdi></div>
            <div v-if="entry.says.length" class="text-secondary small">{{ entry.says.join(' · ') }}</div>
          </div>
          <div class="d-flex flex-column align-items-end gap-1">
            <ScopeBadge v-if="entry.scope" :scope="entry.scope" />
            <WorksTogether v-if="entry.worksTogether" />
            <span v-if="entry.linked" class="badge bg-indigo-lt"><IconLink class="icon me-1" />linked</span>
            <span v-if="entry.asked" class="badge bg-yellow-lt">asked to link</span>
            <span v-if="entry.keyToSave" class="badge bg-yellow-lt"><IconKey class="icon me-1" />key to save</span>
          </div>
        </div>
      </button>
      <div v-if="loading" class="list-group-item text-secondary">Loading networks…</div>
    </div>
  </div>
</template>
