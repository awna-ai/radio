<script setup lang="ts">
import { computed } from 'vue'
import { TButton, TStatus } from 'tabler-vue'
import { IconMessages, IconScale, IconUsersGroup, IconFileText, IconPlugConnected } from '@tabler/icons-vue'
import type { About, Computer } from '../transport'
import type { Network } from '../networks'
import type { HeaderState, RadioTab } from '../tabs'
import { useRadioWords } from '../words'
import RadioMark from './RadioMark.vue'

const props = defineProps<{ state: HeaderState; about: About | null; computers: Computer[] | null; networks: Network[]; tab: RadioTab }>()
const emit = defineEmits<{ 'update:tab': [tab: RadioTab]; openJoin: [] }>()
const words = useRadioWords()
const statuses = {
  running: { color: 'green', label: 'Running' },
  stopping: { color: 'yellow', label: 'Stopping' },
  'not-running': { color: 'red', label: 'Not running' },
  checking: { color: 'secondary', label: 'Checking' },
  unknown: { color: 'secondary', label: 'Unknown' },
} as const
const status = computed(() => statuses[props.state])
const tabs = computed(() => [
  { key: 'rooms', label: 'Rooms', icon: IconMessages },
  { key: 'deliberations', label: words.deliberations, icon: IconScale },
  { key: 'networks', label: 'Networks', icon: IconUsersGroup },
  { key: 'status', label: 'Status and log', icon: IconFileText },
] satisfies { key: RadioTab; label: string; icon: typeof IconMessages }[])
const detail = computed(() => {
  const parts: string[] = []
  if (props.about !== null) parts.push(`Version ${props.about.version}`)
  const networks = props.networks.filter(network => network.state === 'member')
  if (networks.some(network => network.scope !== 'personal')) parts.push(`${networks.length} ${networks.length === 1 ? 'network' : 'networks'}`)
  else if (props.computers !== null) {
    const count = props.computers.filter((computer) => computer.state === 'accepted').length
    parts.push(count === 0 ? `${words.thisComputer} only`
      : `${words.thisComputer} and ${count} other ${count === 1 ? 'computer' : 'computers'}`)
  }
  const apps = props.about?.apps.map((app) => app.app) ?? []
  if (apps.length) {
    const names = apps.length === 1 ? apps[0] : `${apps.slice(0, -1).join(', ')} and ${apps[apps.length - 1]}`
    parts.push(`used by ${names}`)
  }
  return parts.join(' · ')
})
function select(tab: RadioTab): void {
  if (tab !== props.tab) emit('update:tab', tab)
}
</script>

<template>
  <div class="card mb-3">
    <div class="card-body">
      <div class="row g-3 align-items-center">
        <div class="col-auto"><RadioMark /></div>
        <div class="col">
          <div class="fw-bold">Radio <TStatus :color="status.color" dot :animated="state === 'running'" class="ms-2">{{ status.label }}</TStatus></div>
          <div v-if="detail" class="text-secondary small">{{ detail }}</div>
        </div>
        <div class="col-12 col-md-auto btn-list">
          <TButton size="sm" type="button" @click="select('status')"><IconFileText class="icon me-1" />Status and log</TButton>
          <TButton size="sm" type="button" @click="emit('openJoin')"><IconPlugConnected class="icon me-1" />Join a network</TButton>
        </div>
      </div>
    </div>
    <div class="card-header border-top">
      <ul class="nav nav-tabs card-header-tabs">
        <li v-for="item in tabs" :key="item.key" class="nav-item">
          <button type="button" class="nav-link" :class="{ active: tab === item.key }"
                  :aria-current="tab === item.key ? 'page' : undefined" @click="select(item.key)">
            <component :is="item.icon" class="icon me-2" />{{ item.label }}
          </button>
        </li>
      </ul>
    </div>
  </div>
</template>
