<script setup lang="ts">
import { IconAlertTriangle, IconFingerprint, IconUserCheck, IconUserQuestion } from '@tabler/icons-vue'
import { inQuotes } from '../quotes'
import type { Quote, QuotedMessage } from '../quotes'
import type { Message } from '../rooms'
import { formatWhen } from '../when'
defineProps<{ message: Message; now: number }>()
/** Radio's own word for a person, else the kind the writer's side gave. Only in these scopes is `human` always the person here. */
function writer(quote: Quote, { author }: QuotedMessage): string {
  if (author.kind === 'human' && ['internal', 'external'].includes(quote.scope)) return 'person at this computer'
  return ['human', 'person'].includes(author.kind) ? 'person' : inQuotes(author.kind)
}
</script>

<template>
  <!-- Every name is somebody else's text, so it stands in quotes and apart; only Radio's own word about one is a badge. -->
  <template v-if="message.quote">
    <p v-if="message.quote.note" class="text-break">{{ message.quote.note }}</p>
    <blockquote v-for="said in message.quote.messages" :key="said.seq" class="blockquote text-break">
      <p>{{ said.body }}</p>
      <footer class="blockquote-footer">
        <bdi>{{ inQuotes(said.author.name) }}</bdi> · {{ writer(message.quote, said) }}, {{ formatWhen(said.sentAt, now) }},
        from <template v-if="!said.participant">a computer that calls itself <bdi>{{ inQuotes(said.authorHost) }}</bdi></template>
        <template v-else-if="said.participant.name === undefined">a computer with no name</template>
        <bdi v-else>{{ inQuotes(said.participant.name) }}</bdi>
        <span class="d-inline-flex flex-wrap gap-1">
          <span v-if="said.participant" class="badge bg-secondary-lt font-monospace text-wrap" title="Key fingerprint"><IconFingerprint class="icon me-1" />{{ said.participant.fingerprint }}</span>
          <span v-if="said.participant?.vouched" class="badge bg-green-lt" title="Someone who lets computers into that network vouched for this name"><IconUserCheck class="icon me-1" />vouched for</span>
          <span v-else-if="said.participant?.name !== undefined || !said.participant" class="badge bg-yellow-lt" title="Nobody has vouched for this name"><IconUserQuestion class="icon me-1" />unverified</span>
          <span v-if="said.participant?.duplicateName" class="badge bg-red-lt"><IconAlertTriangle class="icon me-1" />name used by another computer too</span>
        </span>
      </footer>
    </blockquote>
    <div class="text-secondary small text-break">From <bdi>{{ message.quote.networkName ?? message.quote.network }}</bdi>, room <bdi>{{ inQuotes(message.quote.title || message.quote.room) }}</bdi></div>
    <div v-if="message.quote.leftOut" class="text-secondary small">{{ message.quote.leftOut === 1 ? '1 message' : `${message.quote.leftOut} messages` }} between them left out</div>
  </template>
  <!-- Without its parts it may be Radio's fenced text, which only reads as fenced line by line. -->
  <template v-else><div v-for="(line, index) in message.body.split('\n')" :key="index" class="text-break">{{ line || '\u00a0' }}</div></template>
</template>
