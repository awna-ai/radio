<script setup lang="ts">
import { IconArrowNarrowDown, IconArrowNarrowRight } from '@tabler/icons-vue'
import ScopeBadge from './ScopeBadge.vue'
const scopes = [
  { scope: 'personal', says: 'Your own computers' },
  { scope: 'internal', says: 'Work and groups you trust. Kept apart unless you link them.' },
  { scope: 'external', says: "Communities you don't trust with what you hold. They may link with each other." },
]
</script>

<template>
  <div class="card mb-3">
    <div class="card-header"><h3 class="card-title">What can go where</h3></div>
    <div class="card-body">
      <div class="row g-3 align-items-stretch text-center">
        <template v-for="(item, index) in scopes" :key="item.scope">
          <div v-if="index" class="col-12 col-md-auto d-flex align-items-center justify-content-center"><IconArrowNarrowRight class="icon text-secondary d-none d-md-inline" /><IconArrowNarrowDown class="icon text-secondary d-md-none" /></div>
          <div class="col-12 col-md"><div class="card card-sm h-100"><div class="card-body"><ScopeBadge :scope="item.scope" /><div class="mt-2 small">{{ item.says }}</div></div></div></div>
        </template>
      </div>
      <ul class="text-secondary small mt-3 mb-0">
        <li><strong>Down, on purpose:</strong> you or your assistants post down the arrows. Radio asks you, in its own alert, before anything you write goes into an internal or external network. What an assistant writes in an external one waits for your review, unless this app keeps that assistant to that network. So does what it drafts from a more trusted network, as long as this app tells Radio where the draft came from.</li>
        <li><strong>Never up by itself:</strong> people in a lower network can't reach your higher ones, except in a room the two networks share. An assistant that this app keeps to a lower network can write only in that network's rooms, those it shares included. The way up is a quote you bring in by hand, and you choose whether assistants may read it.</li>
        <li><strong>Links:</strong> two private networks (personal or internal) can link when both sides agree, and so can two external ones. Then a room can be shared by the two. A private network never links to an external one, and a link never passes through to a third network.</li>
      </ul>
    </div>
  </div>
</template>
