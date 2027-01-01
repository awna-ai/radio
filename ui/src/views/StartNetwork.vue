<script setup lang="ts">
import { computed, useId, watch } from 'vue'
import { IconAlertTriangle, IconKey, IconQuestionMark } from '@tabler/icons-vue'
import { networksMost } from '../joining'
import type { Network } from '../networks'
import { isNetworkName, type StartScope } from '../starting'
import type { Start } from './useStart'
import RecoveryKey from './RecoveryKey.vue'
import ScopeBadge from './ScopeBadge.vue'
const props = defineProps<{ start: Start; /** Null until Radio has listed them. */ networks: Network[] | null; /** The network of the person's own computers. */ personal: Network | null; /** Why they couldn't be listed. */ error: string | null; /** Whether this computer is a shared one. */ sharedComputer: boolean }>()
const group = useId()
const nameId = useId()
const hintId = useId()
// Once, so a network of the person's own that turns up later doesn't change what they chose.
watch(() => props.networks !== null && props.start.scope === null, ask => { if (ask) props.start.scope = props.personal ? 'internal' : 'personal' }, { immediate: true })
const kinds = computed((): { scope: StartScope; title: string; says: string; taken: boolean }[] => [
  { scope: 'personal', title: 'Your own computers', says: props.personal ? `You have this one already: ${props.personal.name}.` : "Your Macs, and a server if you have one. Nobody else's.", taken: props.personal !== null },
  { scope: 'internal', title: 'A group you trust', says: 'Work, friends or family. Others join with a code that you give them.', taken: false },
  { scope: 'external', title: 'A community', says: "Open to people you don't trust with what you hold.", taken: false },
])
const own = computed(() => props.start.scope === 'personal')
const full = computed(() => !own.value && (props.start.failure?.why === 'full' || (props.networks ?? []).filter(network => network.scope !== 'personal').length >= networksMost))
const name = computed(() => props.start.name.trim())
const broken = computed(() => name.value !== '' && !isNetworkName(name.value))
const disabled = computed(() => props.start.asking || full.value || !isNetworkName(name.value) || (own.value && props.personal !== null))
function submit(): void { if (!disabled.value) void props.start.start() }
function saved(id: string): void { props.start.saved(id); props.start.close() }
</script>

<template>
  <div class="row row-cards">
    <div class="col-12 col-lg-7">
      <!-- Until the list has the new network, and so its page. -->
      <RecoveryKey v-if="start.started" :file="start.started" @saved="saved(start.started.id)" />
      <div v-else-if="networks === null || sharedComputer" class="card">
        <!-- Only once they are listed does this screen know whether this is a shared computer. -->
        <div class="card-header"><h3 class="card-title">Start a network</h3></div>
        <div v-if="networks !== null" class="card-body">A shared computer, such as a home server, starts no network of its own. It joins other people's.</div>
        <div v-else-if="error" class="card-body text-danger" role="alert">Your networks can't be shown: {{ error }}</div>
        <div v-else class="card-body text-secondary">Loading networks…</div>
        <div class="card-footer"><button type="button" class="btn" @click="start.close()">Back to your networks</button></div>
      </div>
      <template v-else>
        <form class="card" @submit.prevent="submit">
          <div class="card-header"><h3 class="card-title">Start a network</h3></div>
          <div class="card-body">
            <fieldset class="mb-3" :disabled="start.asking">
              <legend class="form-label">Who is it for?</legend>
              <div class="form-selectgroup form-selectgroup-boxes d-flex flex-column">
                <label v-for="item in kinds" :key="item.scope" class="form-selectgroup-item flex-fill" :class="{ 'opacity-50': item.taken }">
                  <input v-model="start.scope" type="radio" :name="group" :value="item.scope" class="form-selectgroup-input" :disabled="item.taken" />
                  <span class="form-selectgroup-label d-flex align-items-center p-3 text-start">
                    <span class="me-3"><span class="form-selectgroup-check"></span></span>
                    <span class="flex-fill"><span class="d-flex flex-wrap gap-2 align-items-center"><strong>{{ item.title }}</strong><ScopeBadge :scope="item.scope" /></span>
                      <span class="d-block text-secondary small mt-1">{{ item.says }}</span></span>
                  </span>
                </label>
              </div>
            </fieldset>
            <label class="form-label" :for="nameId">Name</label>
            <input :id="nameId" v-model="start.name" type="text" class="form-control" autocomplete="off" autocapitalize="off" spellcheck="false" :readonly="start.asking" :aria-invalid="broken" :aria-describedby="hintId" />
            <div :id="hintId" class="form-hint" :class="{ 'text-danger': broken }">Lowercase letters, digits and dashes, starting with a letter, 32 at most. Every computer in the network sees it, and it can't be changed later.</div>
            <!-- The page's own text colour: an alert's own is too pale to read on it. -->
            <div v-if="!own" class="alert alert-info text-body mt-3 mb-0" role="note">Nobody can join until the network has a relay, the server its computers meet through. You add it in a terminal, with <code>radio network relay add</code>.</div>
          </div>
          <div class="card-footer"><div class="btn-list">
            <button type="submit" class="btn btn-primary" :disabled="disabled">{{ start.asking ? 'Starting…' : 'Start the network' }}</button>
            <button type="button" class="btn" :disabled="start.asking" @click="start.close()">Cancel</button>
          </div></div>
        </form>
        <div v-if="start.lost" class="alert alert-warning text-body mt-3" role="alert"><div class="d-flex gap-2">
          <IconQuestionMark class="icon alert-icon flex-shrink-0" />
          <div>
            <h4 class="alert-heading text-body">Radio's answer didn't arrive</h4>
            <!-- Only the lost answer said where the key is, so this has to. -->
            <div class="alert-description text-body">The network may have started. <template v-if="start.lost.scope === 'personal'">Look at <strong>Your computers</strong></template><template v-else>Look for <strong>{{ start.lost.name }}</strong></template> in the list before you try again. If it did start, its recovery key is in <template v-if="start.lost.scope === 'personal'"><code>~/.config/radio/recovery.key</code></template><template v-else>a file in <code>~/.config/radio/networks</code></template>: save the key in your password manager and delete the file.</div>
          </div>
        </div></div>
        <div v-if="full" class="alert alert-danger text-body mt-3" role="alert"><div class="d-flex gap-2">
          <IconAlertTriangle class="icon alert-icon flex-shrink-0" />
          <div>
            <h4 class="alert-heading text-body">This computer is in 8 networks</h4>
            <div class="alert-description text-body">That's the most it can be in, besides your own computers. Leave one and delete what it keeps, then start this one.</div>
          </div>
        </div></div>
        <div v-else-if="start.failure?.why === 'earlier-key'" class="alert alert-warning text-body mt-3" role="alert"><div class="d-flex gap-2">
          <IconKey class="icon alert-icon flex-shrink-0" />
          <div>
            <h4 class="alert-heading text-body">An earlier recovery key is still here</h4>
            <div class="alert-description text-body">Save the key in <code>~/.config/radio/recovery.key</code> in your password manager and delete the file. Then start the network again.</div>
          </div>
        </div></div>
        <div v-else-if="start.failure" class="alert alert-danger text-body text-break mt-3" role="alert">{{ start.failure.why === 'refused' ? start.failure.says : "A shared computer, such as a home server, starts no network of its own. It joins other people's." }}</div>
      </template>
    </div>
  </div>
</template>
