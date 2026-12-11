<script setup lang="ts">
import { IconArrowLeft } from '@tabler/icons-vue'
import { useRadioWords } from '../words'
import PanelList from './PanelList.vue'
import Deliberation from './Deliberation.vue'
defineProps<{ onStartRadio?: () => unknown }>()
const panel = defineModel<string | null>('panel', { required: true })
const emit = defineEmits<{ log: [] }>()
const words = useRadioWords()
</script>

<template>
  <template v-if="panel !== null">
    <div class="mb-3"><button type="button" class="btn btn-sm" @click="panel = null"><IconArrowLeft class="icon me-1" />All {{ words.deliberations }}</button></div>
    <Deliberation :key="panel" :room="panel" :on-start-radio="onStartRadio" @log="emit('log')" />
  </template>
  <PanelList v-else :on-start-radio="onStartRadio" @panel="panel = $event" @log="emit('log')" />
</template>
