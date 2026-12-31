<script setup lang="ts">
/** With `onClose`, the person can put it away: nothing tells an app of a Cancel. `unseen`: no answer of theirs shows on this screen, a yes neither. */
defineProps<{ onClose?: () => void; unseen?: boolean }>()
</script>

<template>
  <div class="alert alert-info mt-2 mb-0" :class="{ 'alert-dismissible': onClose }" role="status">
    <span><template v-if="unseen">Radio asked you about this in its own alert. This screen can't see what you chose there, so close this once you have answered. </template><template v-else>Radio asks you about this in its own alert, for two minutes once it shows. </template><slot /></span>
    <button v-if="onClose" type="button" class="btn-close" aria-label="Close" @click="onClose()" />
  </div>
</template>
