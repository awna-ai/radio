<script setup lang="ts">
import { IconInfoCircle } from '@tabler/icons-vue'
import type { RoundGroup } from '../panels'
import { authorInitial, authorKind, authorName, authorTone, describeMessage } from '../people'
import { useRadioWords } from '../words'
import QuoteBadges from './QuoteBadges.vue'
import QuoteBody from './QuoteBody.vue'
defineProps<{ groups: RoundGroup[]; now: number }>()
const words = useRadioWords()
</script>

<template>
  <template v-for="(group, index) in groups" :key="group.number">
    <div class="subheader" :class="index === 0 ? 'mb-2' : 'mt-3 mb-2'">{{ group.label }}</div>
    <template v-for="entry in group.entries" :key="entry.message.seq">
      <div v-if="entry.message.kind === 'quote'" class="card card-sm mb-2"><div class="card-body">
        <div class="fw-bold">{{ describeMessage(entry.message, words.person) }}</div>
        <QuoteBadges v-if="entry.message.quote" :quote="entry.message.quote" class="mb-2" />
        <QuoteBody v-if="entry.message.quote" :quote="entry.message.quote" :now="now" /><p v-else class="mb-0">{{ entry.message.body }}</p>
      </div></div>
      <div v-else-if="entry.kind === 'note'" class="text-center text-secondary small my-2">{{ describeMessage(entry.message, words.person) }}</div>
      <div v-else class="card card-sm mb-2" :class="{ 'border-warning': entry.kind === 'interjection' }">
        <div class="card-body">
          <div class="d-flex align-items-center gap-2 mb-2">
            <span class="avatar avatar-sm" :class="authorTone(entry.message.author, words.person)">{{ authorInitial(entry.message.author, words.person) }}</span>
            <span class="fw-bold">{{ authorName(entry.message.author, words.person) }}<span v-if="authorKind(entry.message.author, words.person) !== null" class="text-secondary"> · {{ authorKind(entry.message.author, words.person) }}</span></span>
            <span v-if="entry.kind === 'interjection'" class="badge bg-yellow-lt">interjected</span>
          </div>
          <template v-if="entry.kind === 'interjection'">
            <p class="mb-1">{{ entry.message.body }}</p>
            <div class="text-secondary small"><IconInfoCircle class="icon me-1" />Every seat reads this before its next turn. It is not a vote.</div>
          </template>
          <template v-else-if="entry.turn">
            <p v-if="entry.turn.text" class="mb-2">{{ entry.turn.text }}</p>
            <ol v-if="entry.turn.items" class="mb-2"><li v-for="(item, itemIndex) in entry.turn.items" :key="itemIndex">{{ item }}</li></ol>
            <p v-if="entry.turn.draft" class="mb-2">{{ entry.turn.draft }}</p>
            <div v-if="entry.turn.agreeWith" class="text-secondary small mb-1">Agrees with {{ entry.turn.agreeWith }}</div>
            <div v-if="entry.turn.objections" class="text-secondary small"><IconInfoCircle class="icon me-1" />Objection: {{ entry.turn.objections }}</div>
          </template>
        </div>
      </div>
    </template>
  </template>
</template>
