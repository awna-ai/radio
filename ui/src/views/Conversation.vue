<script setup lang="ts">
import { computed } from 'vue'
import type { Room, Message, StatusLine, Member } from '../rooms'
import { isPerson, authorKind, authorName, authorInitial, authorLabel, authorTone, describeMessage } from '../people'
import { formatWhen } from '../when'
import { useRadioWords } from '../words'
import QuoteBadges from './QuoteBadges.vue'
import QuoteBody from './QuoteBody.vue'
const props = defineProps<{ room: Room; messages: Message[]; status: StatusLine[]; now: number }>()
const words = useRadioWords()
const authors = computed(() => {
  const distinct = new Map<string, Member>()
  for (const message of [...props.messages].reverse()) {
    const key = JSON.stringify([message.author.kind, message.author.name])
    if (message.kind === 'post' && !distinct.has(key)) distinct.set(key, message.author)
    if (distinct.size === 5) break
  }
  return [...distinct.values()]
})
</script>

<template>
  <div class="card">
    <div class="card-header">
      <div><h3 class="card-title">{{ room.title }}</h3><div class="text-secondary small">on {{ words.thisComputer }}</div></div>
      <div class="card-actions"><div class="avatar-list avatar-list-stacked">
        <span v-for="author in authors" :key="JSON.stringify([author.kind, author.name])" class="avatar avatar-sm" :class="authorTone(author, words.person)">{{ authorInitial(author, words.person) }}</span>
      </div></div>
    </div>
    <div v-if="status.length" class="card-body border-bottom py-2">
      <div class="subheader mb-1">Status lines</div>
      <div class="d-flex flex-wrap gap-2"><span v-for="line in status" :key="line.key" class="badge text-wrap text-break text-start" :class="authorTone(line.setBy, words.person)">{{ line.key }} · {{ line.line }} · {{ authorLabel(line.setBy, words.person) }}</span></div>
    </div>
    <div class="card-body"><div class="chat"><div class="chat-bubbles">
      <template v-for="message in messages" :key="message.seq">
        <!-- What a quote holds is other people's words, so it is never drawn as the person's own bubble. -->
        <div v-if="message.kind === 'quote'" class="row align-items-end">
          <div class="col-auto"><span class="avatar" :class="authorTone(message.author, words.person)">{{ authorInitial(message.author, words.person) }}</span></div>
          <div class="col col-lg-8"><div class="chat-bubble">
            <div class="chat-bubble-title">
              <div class="row"><div class="col chat-bubble-author">{{ describeMessage(message, words.person) }}</div><div class="col-auto chat-bubble-date">{{ formatWhen(message.sentAt, now) }}</div></div>
              <QuoteBadges v-if="message.quote" :quote="message.quote" />
            </div>
            <div class="chat-bubble-body"><QuoteBody v-if="message.quote" :quote="message.quote" :now="now" /><p v-else>{{ message.body }}</p></div>
          </div></div>
        </div>
        <div v-else-if="message.kind !== 'post'" class="text-center text-secondary small my-2">{{ describeMessage(message, words.person) }}</div>
        <div v-else class="row align-items-end" :class="{ 'justify-content-end': isPerson(message.author, words.person) }">
          <div v-if="!isPerson(message.author, words.person)" class="col-auto"><span class="avatar" :class="authorTone(message.author, words.person)">{{ authorInitial(message.author, words.person) }}</span></div>
          <div class="col col-lg-8"><div class="chat-bubble" :class="{ 'chat-bubble-me': isPerson(message.author, words.person) }">
            <div class="chat-bubble-title"><div class="row">
              <div class="col chat-bubble-author">{{ authorName(message.author, words.person) }}<span v-if="authorKind(message.author, words.person) !== null" class="text-secondary"> · {{ authorKind(message.author, words.person) }}</span></div>
              <div class="col-auto chat-bubble-date">{{ formatWhen(message.sentAt, now) }}</div>
            </div></div>
            <div class="chat-bubble-body"><p>{{ message.body }}</p></div>
          </div></div>
          <div v-if="isPerson(message.author, words.person)" class="col-auto"><span class="avatar" :class="authorTone(message.author, words.person)">{{ authorInitial(message.author, words.person) }}</span></div>
        </div>
      </template>
    </div></div></div>
    <slot />
  </div>
</template>
