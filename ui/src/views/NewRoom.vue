<script setup lang="ts">
import { nextTick, onBeforeUnmount, onMounted, ref, useId, type UnwrapNestedRefs } from 'vue'
import { apart, local, networkLabel, shared, type Network } from '../networks'
import { isRoomId } from '../roomIds'
import AskedNote from './AskedNote.vue'
import type { useNewRoom } from './useNewRoom'
const props = defineProps<{ /** What the person filled in and what came of it, which the view keeps. */ form: UnwrapNestedRefs<ReturnType<typeof useNewRoom>>; networks: Network[] }>()
const titleId = useId()
const roomId = useId()
const whereId = useId()
const titleInput = ref<HTMLInputElement | null>(null)
onMounted(() => {
  if (props.form.fresh) titleInput.value?.focus()
  props.form.fresh = false
})
// The form changes places as the first room comes or the last one goes. That keeps the focus in the title; a form that comes back later doesn't.
onBeforeUnmount(() => {
  if (document.activeElement !== titleInput.value) return
  props.form.fresh = true
  void nextTick(() => { props.form.fresh = false })
})
</script>

<template>
  <form class="card" @submit.prevent="form.submit">
    <div class="card-header"><h3 class="card-title">New room</h3></div>
    <div class="card-body">
      <div class="mb-3">
        <label class="form-label" :for="titleId">Title</label>
        <input :id="titleId" ref="titleInput" v-model="form.title" type="text" class="form-control" maxlength="120" :readonly="form.sending" />
      </div>
      <div v-if="form.open.length" class="mb-3">
        <label class="form-label" :for="whereId">Where</label>
        <select :id="whereId" v-model="form.where" class="form-select" :disabled="form.sending">
          <option :value="local">This computer: only you, here</option>
          <option v-for="item in form.open" :key="item.id" :value="item.id">{{ apart(networkLabel(item.id, networks)) }} ({{ item.scope }})</option>
        </select>
        <div v-if="form.network" class="form-hint">{{ shared(form.network.scope) ? "Radio asks you first, in its own alert. Only this computer is in the room until others are invited, which this screen can't do yet." : 'All of your computers in this network get the room.' }}</div>
      </div>
      <label class="form-label" :for="roomId">Room id</label>
      <input :id="roomId" :value="form.id" type="text" class="form-control" maxlength="64" autocomplete="off" spellcheck="false" :readonly="form.sending" @input="form.editId" />
      <div class="form-hint" :class="{ 'text-danger': form.id !== '' && !isRoomId(form.id) }">Made from the title. Letters, digits, dots, dashes and underscores, at most 64.</div>
    </div>
    <div class="card-footer">
      <div class="btn-list">
        <button type="submit" class="btn btn-primary" :disabled="form.disabled">Open room</button>
        <button type="button" class="btn" :disabled="form.sending" @click="form.close">{{ form.asked === null ? 'Cancel' : 'Close' }}</button>
      </div>
      <AskedNote v-if="form.asked !== null">The room opens here once you say yes there. If you said no, or it ran out, choose Open room again.</AskedNote>
      <div v-if="form.error" class="invalid-feedback d-block text-break">{{ form.error }}</div>
    </div>
  </form>
</template>
