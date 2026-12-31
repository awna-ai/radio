<script setup lang="ts">
import { computed } from 'vue'
import { IconAlertTriangle, IconCheck, IconClock } from '@tabler/icons-vue'
import { authorInitial, authorKind, authorName, authorTone, describeWaiting, isPerson } from '../people'
import type { OutboxEntry } from '../rooms'
import { formatWhen } from '../when'
import { useRadioWords } from '../words'
const props = defineProps<{ entries: OutboxEntry[]; now: number }>()
const words = useRadioWords()
/** How many are drawn: those Radio couldn't deliver stay for thirty days, and a computer that is off can leave a thousand waiting. */
const most = 50
const shown = computed(() => props.entries.slice(-most))
const states = { waiting: 'Sent, not delivered yet', delivered: 'Delivered', unreachable: "Room unreachable. Radio doesn't send this again, but it may still have arrived: look for it before you send it again." }
const icons = { waiting: IconClock, delivered: IconCheck, unreachable: IconAlertTriangle }
</script>

<template>
  <!-- What members of this computer wrote for a room another computer keeps, until that computer has it. -->
  <div v-if="entries.length > most" class="text-center text-secondary small my-2">{{ entries.length - most }} earlier ones from this computer are not shown.</div>
  <template v-for="entry in shown" :key="entry.id">
    <div v-if="entry.kind !== 'post'" class="text-center text-secondary small my-2"><bdi>{{ describeWaiting(entry, words.person) }}</bdi> · <span :class="{ 'text-danger': entry.state === 'unreachable' }">{{ states[entry.state] }}</span></div>
    <div v-else class="row align-items-end" :class="{ 'justify-content-end': isPerson(entry.author, words.person) }">
      <div v-if="!isPerson(entry.author, words.person)" class="col-auto"><span class="avatar" :class="authorTone(entry.author, words.person)">{{ authorInitial(entry.author, words.person) }}</span></div>
      <div class="col col-lg-8"><div class="chat-bubble" :class="{ 'chat-bubble-me': isPerson(entry.author, words.person) }">
        <div class="chat-bubble-title"><div class="row">
          <div class="col chat-bubble-author"><bdi>{{ authorName(entry.author, words.person) }}</bdi><span v-if="authorKind(entry.author, words.person) !== null" class="text-secondary"> · {{ authorKind(entry.author, words.person) }}</span></div>
          <div class="col-auto chat-bubble-date">{{ formatWhen(entry.sentAt, now) }}</div>
        </div></div>
        <div class="chat-bubble-body"><p>{{ entry.body }}</p></div>
        <div class="small" :class="entry.state === 'unreachable' ? 'text-danger' : 'text-secondary'"><component :is="icons[entry.state]" class="icon me-1" />{{ states[entry.state] }}</div>
      </div></div>
      <div v-if="isPerson(entry.author, words.person)" class="col-auto"><span class="avatar" :class="authorTone(entry.author, words.person)">{{ authorInitial(entry.author, words.person) }}</span></div>
    </div>
  </template>
</template>
