<script setup lang="ts">
import { computed, ref, watch } from 'vue'
import { IconLogout, IconTrash } from '@tabler/icons-vue'
import { apart, type Network } from '../networks'
import { deleteLeft, leaveNetwork, standingWords } from '../standing'
import { radioTransport } from '../transport'
/** Leaving a network, then deleting what stays of it. Radio asks about neither, so this does. */
const props = defineProps<{ network: Network; label: string }>()
const emit = defineEmits<{ changed: [] }>()
const transport = radioTransport.useBackend()
const left = computed(() => props.network.state === 'left')
const confirming = ref(false)
const busy = ref(false)
const error = ref<string | null>(null)
watch(() => props.network.state, () => { confirming.value = false; error.value = null })
async function go(): Promise<void> {
  if (busy.value) return
  busy.value = true
  error.value = null
  try { await (left.value ? deleteLeft : leaveNetwork)(transport, props.network.id) }
  catch (reason) { error.value = standingWords(reason, apart(props.label)) }
  finally { busy.value = false; emit('changed') }
}
</script>

<template>
  <div class="card mt-3">
    <div class="card-body">
      <div v-if="!confirming" class="d-flex flex-wrap gap-2 align-items-center justify-content-between">
        <div v-if="left" class="text-secondary small">What <bdi>{{ label }}</bdi> left here stays until you delete it. To join it again, delete it first.</div>
        <div v-else class="text-secondary small">Leaving keeps the rooms of <bdi>{{ label }}</bdi> on this computer, read only, until you delete them.</div>
        <button type="button" class="btn btn-outline-danger btn-sm" @click="confirming = true"><component :is="left ? IconTrash : IconLogout" class="icon me-1" /><span v-if="left">Delete <bdi>{{ label }}</bdi> here</span><span v-else>Leave <bdi>{{ label }}</bdi></span></button>
      </div>
      <template v-else>
        <div v-if="left" class="alert alert-danger" role="alert">
          <div>This deletes the rooms of <bdi>{{ label }}</bdi>, with their messages, and its keys from this computer. They can't be brought back. If you started <bdi>{{ label }}</bdi> and its recovery key is still in a file here, that file goes too, so put the key in a password manager first.<template v-if="network.scope === 'external'">{{ ' ' }}It stays marked external, should you join it again.</template></div>
        </div>
        <div v-else class="alert alert-warning" role="alert">
          <div>To come back you need a new code.<template v-if="network.state === 'member'">{{ ' ' }}Radio doesn't tell the others that this computer left, so it stays in their lists. If you started <bdi>{{ label }}</bdi>, nobody can change its relays, or who lets people in, once this computer left.</template></div>
        </div>
        <div class="btn-list">
          <button type="button" class="btn btn-danger" :disabled="busy" @click="go">{{ left ? 'Delete it all' : 'Leave it' }}</button>
          <button type="button" class="btn" :disabled="busy" @click="confirming = false; error = null">{{ left ? 'Keep it' : 'Stay' }}</button>
        </div>
      </template>
      <div v-if="error" class="invalid-feedback d-block text-break" role="alert">{{ error }}</div>
    </div>
  </div>
</template>
