<script setup lang="ts">
import { computed } from 'vue'
import { local, networkLabel, roomScope, shared, type Network } from '../networks'
import { inQuotes, type Participant } from '../quotes'
import type { Room } from '../rooms'
import { useRadioWords } from '../words'
const props = defineProps<{ room: Pick<Room, 'network' | 'scope' | 'sharedWith'>; networks: Network[]; /** This computer in the room's network, where Radio says. */ own?: Participant }>()
const words = useRadioWords()
const outside = computed(() => !['personal', 'internal'].includes(roomScope(props.room, props.networks)))
</script>

<template>
  <template v-if="room.network === local">You post as yourself.</template>
  <template v-else-if="!shared(room.scope)">You post as yourself, and all of your computers in this network show it.</template>
  <template v-else>
    You post as <bdi>{{ inQuotes(words.person) }}</bdi> from
    <template v-if="own?.name !== undefined"><bdi>{{ inQuotes(own.name) }}</bdi>, this computer's name in </template>
    <template v-else-if="own">this computer, which has no name in </template>
    <template v-else>this computer, in </template>
    <bdi>{{ networkLabel(room.network, networks) }}</bdi>. Radio asks you first, in its own alert.
    <template v-if="outside">People there see that, and this network's own key, never your other networks.</template>
    <template v-if="room.sharedWith !== undefined">{{ ' ' }}People in <bdi>{{ networkLabel(room.sharedWith, networks) }}</bdi> read it too.</template>
  </template>
</template>
