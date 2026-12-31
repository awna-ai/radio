<script setup lang="ts">
import { computed } from 'vue'
import { IconShieldCheck } from '@tabler/icons-vue'
import type { Relays } from './useRelays'
import AskedNote from './AskedNote.vue'
const props = defineProps<{ label: string; relays: Relays; /** Whether this computer is a shared one. */ sharedComputer: boolean }>()
const list = computed(() => props.relays.relays.value)
const error = computed(() => props.relays.error.value)
/** Null until Radio has said which relays are marked. */
const marks = computed(() => props.relays.marks.value)
const marksError = computed(() => props.relays.marksError.value)
const verb = (url: string) => props.relays.marked(url) ? 'Take the mark off' : 'Mark as yours'
</script>

<template>
  <div class="card mb-3">
    <div class="card-header"><h3 class="card-title">Relays</h3></div>
    <div v-if="error" class="alert alert-danger m-3" role="alert">{{ list ? "Relays can't be read again, so this list may be old" : "Relays can't be shown" }}: {{ error }}</div>
    <div v-if="marksError" class="alert alert-danger m-3" role="alert">{{ marks ? "Your marks can't be read again, so what you see here may be old" : "Your marks can't be shown" }}: {{ marksError }}</div>
    <div v-if="list?.length" class="list-group list-group-flush">
      <div v-for="url in list" :key="url" class="list-group-item">
        <div class="d-flex flex-wrap gap-2 align-items-center">
          <bdi class="text-break me-auto">{{ url }}</bdi>
          <template v-if="marks">
            <span v-if="relays.marked(url)" class="badge bg-green-lt"><IconShieldCheck class="icon me-1" />yours or your household's</span>
            <span v-else class="text-secondary small">not marked as yours</span>
            <button v-if="!sharedComputer" type="button" class="btn btn-sm" :aria-label="`${verb(url)}: ${url}`" :disabled="relays.of(url).busy" @click="relays.ask(url, !relays.marked(url))">{{ verb(url) }}</button>
          </template>
        </div>
        <AskedNote v-if="relays.of(url).asked !== null" :on-close="() => relays.close(url)">The alert calls it a relay you trust. It stays {{ relays.marked(url) ? 'marked' : 'unmarked' }} until you choose Change there.</AskedNote>
        <div v-if="relays.of(url).error" class="invalid-feedback d-block text-break" role="alert">{{ relays.of(url).error }}</div>
      </div>
    </div>
    <div v-else-if="list" class="card-body border-bottom">None. Until <bdi>{{ label }}</bdi> has one, its computers can't reach each other.</div>
    <div v-else-if="!error" class="card-body border-bottom text-secondary">Loading relays…</div>
    <div class="card-body text-secondary small">
      <p>A mark says, on this computer only, that you or your household run the relay. Until Radio has passed an outside security review, this computer joins a network only once each relay it uses is marked. In a network, this computer uses the relays listed here, marked or not. Taking a mark off doesn't change that.
        <template v-if="sharedComputer">This is a shared computer, so a mark changes only at its own command line, while Radio is stopped: <code>radio network relay known &lt;address&gt;</code>, with <code>--unmark</code> after it to take one off.</template></p>
      <p class="mb-0">Only the network's founder adds or removes a relay. Adding one takes the relay's secret token, so it is done in a terminal and never here: <code>radio network relay add &lt;network&gt; &lt;address&gt;</code>. That command waits for the token: paste it, press Return, then Control-D. Never put the token in the command itself.</p>
    </div>
  </div>
</template>
