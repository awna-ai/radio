<script setup lang="ts">
import { IconAlertTriangle, IconFingerprint, IconUserCheck, IconUserQuestion } from '@tabler/icons-vue'
import type { Quote } from '../quotes'
import { formatWhen } from '../when'
defineProps<{ quote: Quote; now: number }>()
</script>

<template>
  <!-- Every name is somebody else's text: it stands apart from what is beside it, and only Radio's own word is a badge. -->
  <p v-if="quote.note" class="text-break">{{ quote.note }}</p>
  <blockquote v-for="message in quote.messages" :key="message.seq" class="blockquote text-break">
    <p>{{ message.body }}</p>
    <footer class="blockquote-footer">
      <bdi>{{ message.author.name }}</bdi> · {{ message.author.kind === 'human' ? 'person' : message.author.kind }}, {{ formatWhen(message.sentAt, now) }},
      from <template v-if="!message.participant">a computer that calls itself <bdi>{{ message.authorHost }}</bdi></template>
      <template v-else-if="message.participant.name === undefined">a computer with no name</template>
      <bdi v-else>{{ message.participant.name }}</bdi>
      <span class="d-inline-flex flex-wrap gap-1">
        <span v-if="message.participant" class="badge bg-secondary-lt font-monospace text-wrap" title="Key fingerprint"><IconFingerprint class="icon me-1" />{{ message.participant.fingerprint }}</span>
        <span v-if="message.participant?.vouched" class="badge bg-green-lt" title="Someone who lets computers into that network vouched for this name"><IconUserCheck class="icon me-1" />vouched for</span>
        <span v-else-if="message.participant?.name !== undefined || !message.participant" class="badge bg-yellow-lt" title="Nobody has vouched for this name"><IconUserQuestion class="icon me-1" />unverified</span>
        <span v-if="message.participant?.duplicateName" class="badge bg-red-lt"><IconAlertTriangle class="icon me-1" />name used by another computer too</span>
      </span>
    </footer>
  </blockquote>
  <div class="text-secondary small text-break">From <bdi>{{ quote.title || quote.room }}</bdi>, <bdi>{{ quote.networkName ?? quote.network }}</bdi>{{ quote.leftOut ? ` · ${quote.leftOut === 1 ? '1 message' : `${quote.leftOut} messages`} between them left out` : '' }}</div>
</template>
