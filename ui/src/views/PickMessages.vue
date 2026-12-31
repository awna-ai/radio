<script setup lang="ts">
import { computed, useId } from 'vue'
import { IconArrowBackUp } from '@tabler/icons-vue'
import { canPick, mostMessages } from '../bringing'
import type { Network } from '../networks'
import { authorInitial, authorKind, authorName, authorTone } from '../people'
import type { Message, Room } from '../rooms'
import { formatWhen } from '../when'
import { useRadioWords } from '../words'
import Place from './Place.vue'
import Writer from './Writer.vue'
const props = defineProps<{ room: Room; networks: Network[]; messages: Message[]; now: number }>()
const emit = defineEmits<{ bring: []; done: [] }>()
const picks = defineModel<number[]>({ required: true })
const words = useRadioWords()
const id = useId()
const choices = computed(() => props.messages.filter(canPick))
/** The ticks that still stand by a message, since a moderator can hide one meanwhile. */
const chosen = computed(() => choices.value.filter(message => picks.value.includes(message.seq)).map(message => message.seq))
const full = computed(() => chosen.value.length >= mostMessages)
function toggle(seq: number): void { picks.value = chosen.value.includes(seq) ? chosen.value.filter(item => item !== seq) : [...chosen.value, seq] }
</script>

<template>
  <div class="card">
    <div class="card-header">
      <div><h3 class="card-title">{{ room.title }}</h3><div class="text-secondary small"><Place :room="room" :networks="networks" /> · tick the messages to bring back</div></div>
      <div class="card-actions"><button type="button" class="btn btn-sm" @click="emit('done')">Done</button></div>
    </div>
    <slot />
    <div class="list-group list-group-flush">
      <label v-for="message in choices" :key="message.seq" class="list-group-item" :class="{ active: chosen.includes(message.seq) }">
        <div class="row g-2 align-items-start">
          <div class="col-auto"><input class="form-check-input mt-1" type="checkbox" :checked="chosen.includes(message.seq)" :disabled="full && !chosen.includes(message.seq)" :aria-labelledby="`${id}-${message.seq}`" @change="toggle(message.seq)" /></div>
          <div class="col-auto"><span class="avatar avatar-sm" :class="authorTone(message.author, words.person)">{{ authorInitial(message.author, words.person) }}</span></div>
          <div :id="`${id}-${message.seq}`" class="col">
            <div class="d-flex justify-content-between gap-2"><span class="fw-bold text-break"><bdi>{{ authorName(message.author, words.person) }}</bdi><span v-if="authorKind(message.author, words.person) !== null" class="text-secondary"> · {{ authorKind(message.author, words.person) }}</span></span><span class="text-secondary small">{{ formatWhen(message.sentAt, now) }}</span></div>
            <Writer :message="message" :room="room" :networks="networks" />
            <div class="small text-break">{{ message.body }}</div>
          </div>
        </div>
      </label>
      <div v-if="!choices.length" class="list-group-item text-secondary">No messages to bring back yet.</div>
    </div>
    <div class="card-footer d-flex flex-wrap gap-2 align-items-center">
      <span class="fw-bold">{{ chosen.length }} selected</span>
      <span v-if="full" class="text-secondary small">A quote holds at most {{ mostMessages }} messages.</span>
      <button type="button" class="btn btn-sm btn-ghost-secondary" :disabled="!chosen.length" @click="picks = []">Clear</button>
      <button type="button" class="btn btn-sm btn-primary ms-auto" :disabled="!chosen.length" @click="emit('bring')"><IconArrowBackUp class="icon me-1" />Bring back…</button>
    </div>
  </div>
</template>
