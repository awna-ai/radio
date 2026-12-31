<script setup lang="ts">
import { computed, ref } from 'vue'
import { IconDeviceDesktop } from '@tabler/icons-vue'
import type { Person } from '../networks'
import { inQuotes } from '../quotes'
import { useRadioWords } from '../words'
import ParticipantBadges from './ParticipantBadges.vue'
const props = defineProps<{ people?: Person[]; more: boolean; error: string | null }>()
const words = useRadioWords()
const each = 50
const most = ref(each)
const rows = computed(() => props.people?.slice(0, most.value) ?? [])
</script>

<template>
  <div class="card">
    <div class="card-header"><h3 class="card-title">People</h3></div>
    <div v-if="error" class="alert alert-danger m-3" role="alert">People can't be shown: {{ error }}</div>
    <div v-if="people" class="list-group list-group-flush">
      <!-- Each is one computer by its key there. The names are other people's own words, so they stand in quotes, apart from Radio's. -->
      <div v-for="person in rows" :key="person.key" class="list-group-item">
        <div class="row align-items-center g-2">
          <div class="col-auto"><span class="avatar avatar-sm bg-secondary-lt"><IconDeviceDesktop class="icon" /></span></div>
          <div class="col">
            <div class="text-break"><bdi v-if="person.participant.name !== undefined" class="fw-bold">{{ inQuotes(person.participant.name) }}</bdi><span v-else class="text-secondary">no name</span>{{ ' ' }}<span v-if="person.own" class="text-secondary">{{ words.thisComputer }}</span></div>
            <ParticipantBadges class="mt-1" :participant="person.participant" />
          </div>
        </div>
      </div>
      <div v-if="!people.length" class="list-group-item text-secondary">Nobody yet.</div>
      <div v-if="people.length > most" class="list-group-item"><button type="button" class="btn btn-sm w-100" @click="most += each">Show more of {{ people.length.toLocaleString('en') }}</button></div>
    </div>
    <div v-else-if="!error" class="card-body text-secondary">Loading people…</div>
    <div v-if="people && more" class="card-footer text-secondary small">Radio may have more here than this screen reads.</div>
  </div>
</template>
