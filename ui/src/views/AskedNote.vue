<script setup lang="ts">
/** With `onClose`, the person can put it away: nothing tells an app of a Cancel. */
defineProps<{ onClose?: () => void }>()
</script>

<template>
  <div class="alert alert-info mt-2 mb-0" :class="{ 'alert-dismissible': onClose }" role="status">
    <span>Radio asks you about this in its own alert, for two minutes once it shows. <slot /></span>
    <button v-if="onClose" type="button" class="btn-close" aria-label="Close" @click="onClose()" />
  </div>
</template>
