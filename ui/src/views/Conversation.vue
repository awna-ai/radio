<script setup lang="ts">
import { computed } from 'vue'
import type { Room, Message, StatusLine, Member } from '../rooms'
import { authorName, authorInitial, authorTone, describeMessage } from '../people'
import { formatWhen } from '../when'
import { useRadioWords } from '../words'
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
        <span v-for="author in authors" :key="JSON.stringify([author.kind, author.name])" class="avatar avatar-sm" :class="authorTone(author)">{{ authorInitial(author) }}</span>
      </div></div>
    </div>
    <div v-if="status.length" class="card-body border-bottom py-2">
      <div class="subheader mb-1">Status lines</div>
      <div class="d-flex flex-wrap gap-2"><span v-for="line in status" :key="line.key" class="badge" :class="authorTone(line.setBy)">{{ line.key }} · {{ line.line }} · {{ authorName(line.setBy) }}</span></div>
    </div>
    <div class="card-body"><div class="chat"><div class="chat-bubbles">
      <template v-for="message in messages" :key="message.seq">
        <div v-if="message.kind !== 'post'" class="text-center text-secondary small my-2">{{ describeMessage(message) }}</div>
        <div v-else class="row align-items-end" :class="{ 'justify-content-end': message.author.kind === 'human' }">
          <div v-if="message.author.kind !== 'human'" class="col-auto"><span class="avatar avatar-sm" :class="authorTone(message.author)">{{ authorInitial(message.author) }}</span></div>
          <div class="col col-lg-8"><div class="chat-bubble" :class="{ 'chat-bubble-me': message.author.kind === 'human' }">
            <div class="chat-bubble-title"><div class="row">
              <div class="col chat-bubble-author">{{ authorName(message.author) }}<span v-if="message.author.kind !== 'human'" class="text-secondary"> · {{ message.author.kind }}</span></div>
              <div class="col-auto chat-bubble-date">{{ formatWhen(message.sentAt, now) }}</div>
            </div></div>
            <div class="chat-bubble-body"><p>{{ message.body }}</p></div>
          </div></div>
          <div v-if="message.author.kind === 'human'" class="col-auto"><span class="avatar avatar-sm" :class="authorTone(message.author)">{{ authorInitial(message.author) }}</span></div>
        </div>
      </template>
    </div></div></div>
    <slot />
  </div>
</template>
