<script setup lang="ts">
import { computed } from 'vue'
import { local, networkLabel, shared, type Network } from '../networks'
import { isPerson } from '../people'
import { inQuotes, type Participant } from '../quotes'
import type { Member, Room } from '../rooms'
import { useRadioWords } from '../words'
import ParticipantBadges from './ParticipantBadges.vue'
const props = defineProps<{ message: { author: Member; participant?: Participant; hidden?: true; /** A status line has none. */ authorHost?: string }; room: Pick<Room, 'network' | 'scope' | 'sharedWith'>; networks: Network[] }>()
const words = useRadioWords()
/** In a room others write in the person's own posts go without: only this computer's person is `human` there. */
const show = computed(() => !props.message.hidden && props.room.network !== local
  && (shared(props.room.scope) ? !isPerson(props.message.author, words.person) : props.message.authorHost !== undefined))
const from = computed(() => props.message.participant?.network)
</script>

<template>
  <!-- Names other people chose stand in quotes and apart; only Radio's own word about one is a badge. -->
  <div v-if="show" class="text-secondary small text-break">
    <template v-if="!shared(room.scope)">from <bdi>{{ message.authorHost }}</bdi></template>
    <template v-else>
      from <template v-if="!message.participant && message.authorHost === undefined">a computer Radio doesn't name{{ ' ' }}</template>
      <template v-else-if="!message.participant">a computer that calls itself <bdi>{{ inQuotes(message.authorHost!) }}</bdi></template>
      <template v-else-if="message.participant.name === undefined">a computer with no name</template>
      <bdi v-else>{{ inQuotes(message.participant.name) }}</bdi>{{ ' ' }}<ParticipantBadges :participant="message.participant" />
      <template v-if="room.sharedWith !== undefined"> · <bdi v-if="from !== undefined">{{ networkLabel(from, networks) }}</bdi><template v-else>network not known</template></template>
    </template>
  </div>
</template>
