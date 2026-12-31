<script setup lang="ts">
import { computed, useId } from 'vue'
import { IconAlertTriangle, IconFingerprint, IconPlugConnected, IconShieldCheck } from '@tabler/icons-vue'
import { networksMost } from '../joining'
import { inQuotes } from '../quotes'
import type { Network } from '../networks'
import type { Join } from './useJoin'
import ScopeBadge from './ScopeBadge.vue'
const props = defineProps<{ join: Join; /** Null until Radio has listed them. */ networks: Network[] | null; /** Why it couldn't. */ error: string | null; /** Whether this computer is a shared one. */ sharedComputer: boolean }>()
const emit = defineEmits<{ show: [id: string] }>()
const codeId = useId()
const nameId = useId()
const hintId = useId()
const nameHintId = useId()
const others = computed(() => (props.networks ?? []).filter(network => network.scope !== 'personal'))
const full = computed(() => others.value.length >= networksMost)
const personal = computed(() => props.join.invite?.kind === 'personal')
const relays = computed(() => props.join.invite?.relays.join(', ') ?? '')
const broken = computed(() => props.join.code.trim() !== '' && props.join.invite === null)
const disabled = computed(() => props.join.asking || props.join.invite === null || (full.value && !personal.value))
const minutes = computed(() => props.join.again === 1 ? 'a minute' : `${props.join.again} minutes`)
const listed = computed(() => (props.networks ?? []).some(network => network.id === props.join.network?.id))
function submit(): void { if (!disabled.value) props.join.start() }
</script>

<template>
  <div class="row row-cards">
    <div class="col-12 col-lg-7">
      <div v-if="networks === null" class="card">
        <!-- Only then does this screen know whether this is a shared computer, which joins otherwise. -->
        <div class="card-header"><h3 class="card-title">Join a network</h3></div>
        <div v-if="error" class="card-body text-danger" role="alert">Your networks can't be shown: {{ error }}</div>
        <div v-else class="card-body text-secondary">Loading networks…</div>
        <div class="card-footer text-end"><button type="button" class="btn" @click="join.close()">Back to your networks</button></div>
      </div>
      <div v-else-if="sharedComputer" class="card">
        <div class="card-header"><h3 class="card-title">Join a network</h3></div>
        <div class="card-body">This is a shared computer. It joins networks only from its own command line, with <code>radio network join --shared</code>.</div>
        <div class="card-footer text-end"><button type="button" class="btn" @click="join.close()">Back to your networks</button></div>
      </div>
      <div v-else-if="join.network" class="card">
        <div class="card-header" role="status"><h3 class="card-title">You joined <bdi>{{ inQuotes(join.network.name) }}</bdi></h3><ScopeBadge :scope="join.network.scope" class="ms-2" /></div>
        <div class="card-body">
          <template v-if="join.network.scope === 'personal'">This computer is one of the computers in <bdi>{{ inQuotes(join.network.name) }}</bdi> now.</template>
          <template v-else-if="join.network.confirming">Radio asks you in its own alert whether this network is internal: a trusted work or group network. It counts as external until you choose Change there. If you don't trust it with what you hold, choose Cancel.</template>
          <template v-else-if="join.network.scope === 'external'">It counts as external here, and Radio isn't asking you whether it is internal. If you haven't said which it is, say so with <code>radio network scope &lt;network&gt; internal</code> or <code>external</code> in a terminal: until then no link of this network with another one counts here.</template>
          <template v-else>It counts as {{ join.network.scope }} here.</template>
        </div>
        <div class="card-footer d-flex justify-content-end gap-2">
          <button type="button" class="btn" @click="join.close()">Back to your networks</button>
          <button v-if="listed" type="button" class="btn btn-primary" @click="emit('show', join.network.id)">Show this network</button>
        </div>
      </div>
      <div v-else-if="join.waiting" class="card">
        <div class="card-body d-flex gap-2 align-items-start" role="status">
          <span class="status status-azure"><span class="status-dot status-dot-animated"></span></span>
          <div>
            <h3 class="card-title mb-1">Waiting to be let in</h3>
            <p class="text-secondary small">Whoever made the code sees {{ join.name.trim() ? "the name you gave and this computer's key there" : "this computer's key there" }}. Only the network's founder, or somebody the founder chose for it, can let you in, and only on the computer that made the code. You'll see the network's rooms once they do.</p>
            <p class="text-secondary small mb-0"><template v-if="join.asking">Radio is asking now.</template><template v-else><template v-if="join.silent">But nobody answered last time. </template>This screen asks again {{ minutes }} after it last asked, for as long as it stays open. If you close it or stop asking, the network keeps your request, but you're in only once you join again with the same code and the same name.</template></p>
          </div>
        </div>
        <div class="card-footer d-flex flex-wrap justify-content-end gap-2">
          <button type="button" class="btn" :disabled="join.asking" @click="join.stop()">Stop asking</button>
          <button type="button" class="btn" :disabled="join.asking" @click="join.ask()">Ask again now</button>
          <button type="button" class="btn btn-primary" @click="join.close()">Back to your networks</button>
        </div>
      </div>
      <form v-else class="card" @submit.prevent="submit">
        <div class="card-header"><h3 class="card-title">Join a network</h3></div>
        <div class="card-body">
          <div class="mb-3">
            <label class="form-label" :for="codeId">Invite code</label>
            <input :id="codeId" v-model="join.code" type="password" class="form-control font-monospace" autocomplete="one-time-code" spellcheck="false" :readonly="join.asking" :aria-invalid="broken" :aria-describedby="hintId" />
            <div v-if="broken" :id="hintId" class="form-hint text-danger">This isn't a whole invite code. Copy it again, from its first letter to its last.</div>
            <div v-else :id="hintId" class="form-hint">Treat it like a password. Someone in the network made it for you, or you made it on another computer of yours.</div>
          </div>
          <div v-if="personal" class="alert alert-warning mb-0" role="alert">
            <h4 class="alert-heading">This code is for a personal network</h4>
            <div class="alert-description">It makes this computer one of the computers of whoever made the code: they share rooms with nobody asked, and apps may send files and messages to each other and run work on each other's computers. That computer also learns this one's name and addresses, even if it then refuses. Use the code only if you made it on another computer of yours. It was made by the computer with the key <span class="badge bg-secondary-lt font-monospace" title="Key fingerprint"><IconFingerprint class="icon me-1" />{{ join.invite?.fingerprint }}</span>.</div>
          </div>
          <template v-else>
            <div v-if="join.invite" class="card card-sm mb-3"><div class="card-body text-secondary small">
              Made by the computer with the key <span class="badge bg-secondary-lt font-monospace" title="Key fingerprint"><IconFingerprint class="icon me-1" />{{ join.invite.fingerprint }}</span>.
              <template v-if="relays">Radio asks it through <bdi class="text-break">{{ relays }}</bdi>, which then sees this computer's address.</template>
            </div></div>
            <div class="mb-3">
              <div class="form-label">How you treat this network</div>
              <div class="form-hint">A network you join counts as external: a community you don't trust with what you hold. Once you're in, Radio asks you, where it can show its own alert, whether it is internal: a trusted work or group network, kept apart from your other networks unless you link them.</div>
            </div>
            <div>
              <label class="form-label" :for="nameId">Your name in this network</label>
              <input :id="nameId" v-model="join.name" type="text" class="form-control" maxlength="64" autocomplete="off" :readonly="join.asking" :aria-describedby="nameHintId" />
              <div :id="nameHintId" class="form-hint">Whoever made the code gets it as you ask. Then the people in this network get it, and those of a linked network in a room you share with them. Radio makes a new key for this network, so no key tells another network that it's you. Without a name they see only that key's fingerprint. Once you send a name you can't take it back, only change it.</div>
            </div>
          </template>
          <div v-if="join.error" class="alert alert-danger mt-3 mb-0 text-break" role="alert">{{ join.error }}</div>
        </div>
        <div class="card-footer d-flex justify-content-end gap-2">
          <button type="button" class="btn" :disabled="join.asking" @click="join.close()">Cancel</button>
          <button type="submit" class="btn btn-primary" :disabled="disabled"><IconPlugConnected class="icon me-1" />{{ join.asking ? 'Joining…' : personal ? 'Join these computers' : 'Join' }}</button>
        </div>
      </form>
    </div>
    <div v-if="networks !== null && !sharedComputer && !join.network && !join.waiting" class="col-12 col-lg-5">
      <div v-if="join.relayRefused" class="alert alert-warning" role="alert"><div class="d-flex gap-2">
        <IconShieldCheck class="icon alert-icon flex-shrink-0" />
        <div>
          <h4 class="alert-heading">Not yet: a relay that isn't marked as yours</h4>
          <div class="alert-description">This network uses a relay that you haven't marked as yours or your household's<template v-if="relays">. The code names <bdi class="text-break">{{ relays }}</bdi>, and the network may use others, which its founder knows</template>. Networks on other people's relays open once Radio's outside security review is done. Until then you can join networks on a relay you run, as long as it lets through computers it doesn't know yet. If you run this one, mark it first with <code>radio network relay known &lt;address&gt;</code>, say yes in Radio's own alert, and join again.</div>
        </div>
      </div></div>
      <div v-if="full" class="alert alert-danger" role="alert"><div class="d-flex gap-2">
        <IconAlertTriangle class="icon alert-icon flex-shrink-0" />
        <div>
          <h4 class="alert-heading">This computer has {{ others.length }} networks</h4>
          <div class="alert-description">That's the most one computer can have, besides your own computers. Leave one first; one you left counts until Radio forgets it.</div>
        </div>
      </div></div>
    </div>
  </div>
</template>
