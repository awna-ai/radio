<script setup lang="ts">
import { IconAlertTriangle, IconFingerprint, IconInfoCircle, IconUserCheck, IconUserQuestion } from '@tabler/icons-vue'
import { inQuotes } from '../quotes'
import type { Quote, QuotedMessage, QuotedResult } from '../quotes'
import type { Message } from '../rooms'
import { formatWhen } from '../when'
defineProps<{ message: Message; now: number }>()
/** Radio's own word for a person, else the kind the writer's side gave. Only in these scopes is `human` always the person here. */
function writer(quote: Quote, { author }: QuotedMessage): string {
  if (author.kind === 'human' && ['internal', 'external'].includes(quote.scope)) return 'person at this computer'
  return ['human', 'person'].includes(author.kind) ? 'person' : inQuotes(author.kind)
}
/** How it ended or stood, in this screen's own words. One whose time ran out has no outcome, as one that went on. */
function cameTo({ outcome, rounds }: QuotedResult): string {
  const after = rounds === 1 ? 'after 1 round' : `after ${rounds} rounds`
  if (outcome === 'agreed') return `Agreed ${after}.`
  if (outcome === 'deadlock') return `No agreement: the seats stopped moving closer ${after}.`
  return `Nothing was agreed ${after}.`
}
/** The seats that said nothing in the rounds that had finished, which Radio quotes the last turns of. */
function silent({ messages }: Quote, { seats }: QuotedResult): string[] {
  return seats.filter(seat => !messages.some(said => said.author.name === seat))
}
</script>

<template>
  <!-- Every name is somebody else's text, so it stands in quotes and apart; only Radio's own word about one is a badge. -->
  <template v-if="message.quote">
    <p v-if="message.quote.note" class="text-break">{{ message.quote.note }}</p>
    <template v-if="message.quote.result">
      <p>A proposal, not a decision. {{ cameTo(message.quote.result) }}</p>
      <p v-if="message.quote.result.holdouts.length" class="text-break">Held out, so an agreement does not count them: <template v-for="(name, index) in message.quote.result.holdouts" :key="name">{{ index ? ', ' : '' }}<bdi>{{ inQuotes(name) }}</bdi></template></p>
      <p v-if="silent(message.quote, message.quote.result).length" class="text-break">No turn in a finished round: <template v-for="(name, index) in silent(message.quote, message.quote.result)" :key="name">{{ index ? ', ' : '' }}<bdi>{{ inQuotes(name) }}</bdi></template></p>
      <template v-if="message.quote.result.answer !== undefined">
        <div class="subheader mb-1">Answer</div>
        <blockquote class="blockquote text-break">
          <ol v-if="Array.isArray(message.quote.result.answer)" class="mb-0"><li v-for="(item, index) in message.quote.result.answer" :key="index">{{ item }}</li></ol>
          <p v-else>{{ message.quote.result.answer }}</p>
        </blockquote>
      </template>
      <div class="subheader mb-1">Each seat's last turn in a finished round</div>
    </template>
    <blockquote v-for="said in message.quote.messages" :key="said.seq" class="blockquote text-break">
      <!-- Paragraphs, since the footer below is drawn up into the last one's margin. -->
      <template v-if="said.turn">
        <p v-if="said.turn.text">{{ said.turn.text }}</p>
        <ol v-if="said.turn.items?.length"><li v-for="(item, index) in said.turn.items" :key="index">{{ item }}</li></ol>
        <p v-if="said.turn.draft">{{ said.turn.draft }}</p>
        <p v-if="said.turn.agreeWith" class="text-secondary small">Agrees with <bdi>{{ inQuotes(said.turn.agreeWith) }}</bdi></p>
        <p v-if="said.turn.ratings?.length" class="text-secondary small">Rates <template v-for="([seat, rating], index) in said.turn.ratings" :key="index">{{ index ? ', ' : '' }}<bdi>{{ inQuotes(seat) }}</bdi> {{ rating }}</template></p>
        <p v-if="said.turn.objections" class="text-secondary small"><IconInfoCircle class="icon me-1" />Objection: {{ said.turn.objections }}</p>
        <p v-if="said.turn.after">{{ said.turn.after }}</p>
      </template>
      <p v-else>{{ said.body }}</p>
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
