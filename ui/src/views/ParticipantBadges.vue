<script setup lang="ts">
import { IconAlertTriangle, IconFingerprint, IconUserCheck, IconUserQuestion } from '@tabler/icons-vue'
import type { Participant } from '../quotes'
/** Without a participant there is only the name a computer gives itself. */
defineProps<{ participant?: Participant }>()
</script>

<template>
  <span class="d-inline-flex flex-wrap gap-1">
    <span v-if="participant" class="badge bg-secondary-lt font-monospace text-wrap" title="Key fingerprint"><IconFingerprint class="icon me-1" />{{ participant.fingerprint }}</span>
    <span v-if="participant?.sameFingerprint" class="badge bg-red-lt"><IconAlertTriangle class="icon me-1" />another computer's key starts the same</span>
    <span v-if="participant?.vouched" class="badge bg-green-lt" title="Someone who lets computers into that network vouched for this name"><IconUserCheck class="icon me-1" />vouched for</span>
    <span v-else-if="participant?.name !== undefined || !participant" class="badge bg-yellow-lt" title="Nobody has vouched for this name"><IconUserQuestion class="icon me-1" />unverified</span>
    <span v-if="participant?.duplicateName" class="badge bg-red-lt"><IconAlertTriangle class="icon me-1" />name used by another computer too</span>
  </span>
</template>
