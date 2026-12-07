<script setup lang="ts">
defineProps<{ state: string }>()
</script>

<template>
  <span class="radio-probe">Radio is {{ state }}</span>
</template>
