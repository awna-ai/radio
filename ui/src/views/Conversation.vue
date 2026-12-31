<script setup lang="ts">
import { computed } from 'vue'
import { IconCheckbox, IconEyeOff, IconInfoCircle, IconQuote } from '@tabler/icons-vue'
import { canPick, quotable } from '../bringing'
import { local, type Network } from '../networks'
import type { Room, Message, OutboxEntry, StatusLine, Member } from '../rooms'
import { isPerson, authorKind, authorName, authorInitial, authorLabel, authorTone, describeMessage } from '../people'
import { formatWhen } from '../when'
import { useRadioWords } from '../words'
import QuoteBadges from './QuoteBadges.vue'
import QuoteBody from './QuoteBody.vue'
import Outbox from './Outbox.vue'
import Place from './Place.vue'
import RoomNotes from './RoomNotes.vue'
import Writer from './Writer.vue'
const props = defineProps<{ room: Room; networks: Network[]; messages: Message[]; outbox: OutboxEntry[]; note: string | null; status: StatusLine[]; now: number }>()
const emit = defineEmits<{ /** Bring this message into another room. */ bring: [seq: number]; /** Choose several. */ pick: [] }>()
const words = useRadioWords()
const authors = computed(() => {
  const distinct = new Map<string, Member>()
  for (const message of [...props.messages].reverse()) {
    const key = JSON.stringify([message.author.kind, message.author.name])
    if (message.kind === 'post' && !message.hidden && !distinct.has(key)) distinct.set(key, message.author)
    if (distinct.size === 5) break
  }
  return [...distinct.values()]
})
</script>

<template>
  <div class="card">
    <div class="card-header">
      <div><h3 class="card-title">{{ room.title }}</h3><div class="text-secondary small"><Place :room="room" :networks="networks" /></div></div>
      <div class="card-actions d-flex flex-wrap gap-2 align-items-center"><button v-if="quotable(room)" type="button" class="btn btn-sm" @click="emit('pick')"><IconCheckbox class="icon me-1" />Select messages</button><div class="avatar-list avatar-list-stacked">
        <span v-for="author in authors" :key="JSON.stringify([author.kind, author.name])" class="avatar avatar-sm" :class="authorTone(author, words.person)">{{ authorInitial(author, words.person) }}</span>
      </div></div>
    </div>
    <div v-if="status.length" class="card-body border-bottom py-2">
      <div class="subheader mb-1">Status lines</div>
      <div class="d-flex flex-wrap gap-2"><div v-for="line in status" :key="line.key">
        <span class="badge text-wrap text-break text-start" :class="authorTone(line.setBy, words.person)"><bdi>{{ line.key }} · {{ line.line }}</bdi> · <bdi>{{ authorLabel(line.setBy, words.person) }}</bdi></span>
        <Writer :message="{ author: line.setBy, participant: line.participant }" :room="room" :networks="networks" />
      </div></div>
    </div>
    <div class="card-body">
      <RoomNotes :note="note" :network="room.network" :networks="networks" />
      <div class="chat"><div class="chat-bubbles">
      <template v-for="message in messages" :key="message.seq">
        <div v-if="message.hidden" class="row align-items-end">
          <div class="col-auto"><span class="avatar bg-secondary-lt">·</span></div>
          <div class="col col-lg-8"><div class="chat-bubble">
            <div class="chat-bubble-title"><div class="row"><div class="col chat-bubble-author text-secondary">Hidden</div><div class="col-auto chat-bubble-date">{{ formatWhen(message.sentAt, now) }}</div></div></div>
            <div class="chat-bubble-body"><p class="text-secondary"><IconEyeOff class="icon me-1" />{{ message.body }}</p></div>
            <div v-if="message.note !== undefined" class="text-secondary small text-break"><IconInfoCircle class="icon me-1" />{{ message.note }}</div>
          </div></div>
        </div>
        <!-- What a quote holds is other people's words, so it is never drawn as the person's own bubble. -->
        <div v-else-if="message.kind === 'quote'" class="row align-items-end">
          <div class="col-auto"><span class="avatar" :class="authorTone(message.author, words.person)">{{ authorInitial(message.author, words.person) }}</span></div>
          <div class="col col-lg-8"><div class="chat-bubble">
            <div class="chat-bubble-title">
              <div class="row"><div class="col chat-bubble-author">{{ describeMessage(message, words.person) }}</div><div class="col-auto chat-bubble-date">{{ formatWhen(message.sentAt, now) }}</div></div>
              <Writer :message="message" :room="room" :networks="networks" />
              <QuoteBadges v-if="message.quote" :quote="message.quote" />
            </div>
            <div class="chat-bubble-body"><QuoteBody :message="message" :now="now" :here="room.network === local" /></div>
            <div v-if="message.note !== undefined" class="text-secondary small text-break"><IconInfoCircle class="icon me-1" />{{ message.note }}</div>
          </div></div>
        </div>
        <div v-else-if="message.kind !== 'post'" class="text-center text-secondary small my-2"><bdi>{{ describeMessage(message, words.person) }}</bdi><Writer :message="message" :room="room" :networks="networks" /><div v-if="message.note !== undefined">{{ message.note }}</div></div>
        <div v-else class="row align-items-end" :class="{ 'justify-content-end': isPerson(message.author, words.person) }">
          <div v-if="!isPerson(message.author, words.person)" class="col-auto"><span class="avatar" :class="authorTone(message.author, words.person)">{{ authorInitial(message.author, words.person) }}</span></div>
          <div class="col col-lg-8"><div class="chat-bubble" :class="{ 'chat-bubble-me': isPerson(message.author, words.person) }">
            <div class="chat-bubble-title"><div class="row">
              <div class="col chat-bubble-author"><bdi>{{ authorName(message.author, words.person) }}</bdi><span v-if="authorKind(message.author, words.person) !== null" class="text-secondary"> · {{ authorKind(message.author, words.person) }}</span></div>
              <div class="col-auto chat-bubble-date">{{ formatWhen(message.sentAt, now) }}</div>
            </div><Writer :message="message" :room="room" :networks="networks" /></div>
            <div class="chat-bubble-body"><p>{{ message.body }}</p></div>
            <div v-if="message.note !== undefined" class="text-secondary small text-break"><IconInfoCircle class="icon me-1" />{{ message.note }}</div>
            <div v-if="quotable(room) && canPick(message)" class="mt-2"><button type="button" class="btn btn-sm btn-ghost-secondary ms-n2" @click="emit('bring', message.seq)"><IconQuote class="icon me-1" />Bring into…</button></div>
          </div></div>
          <div v-if="isPerson(message.author, words.person)" class="col-auto"><span class="avatar" :class="authorTone(message.author, words.person)">{{ authorInitial(message.author, words.person) }}</span></div>
        </div>
      </template>
      <Outbox :entries="outbox" :now="now" />
      </div></div>
    </div>
    <slot />
  </div>
</template>
