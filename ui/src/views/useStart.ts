import { onScopeDispose, reactive, ref, watch } from 'vue'
import { isNetworkName, keyFilesKey, loadKeyFiles, saveKeyFiles, startFailure, startNetwork, type KeyFile, type LostStart, type StartFailure, type StartScope } from '../starting'
import type { RadioError, RadioTransport } from '../transport'

/** Starting a network, one at a time. It lives as long as the screen, so an answer that comes while the person looks at another tab isn't lost: nothing else says where the recovery key is. */
export function useStart(transport: RadioTransport, changed: () => void) {
  /** Whether the form stands there in place of the networks. */
  const open = ref(false)
  /** Null until the person's networks are known, which decide what is offered first. */
  const scope = ref<StartScope | null>(null)
  const name = ref('')
  const asking = ref(false)
  const failure = ref<StartFailure | null>(null)
  /** Kept until the person closes each: nothing else says where that network's key would be. */
  const lost = ref<LostStart[]>([])
  /** The network that was just started, until the screen shows its page. */
  const started = ref<KeyFile | null>(null)
  const keys = ref<KeyFile[]>(loadKeyFiles() ?? [])
  watch([scope, name], () => { failure.value = null }, { flush: 'sync' })
  function stored({ key }: StorageEvent): void { if (key === null || key === keyFilesKey) keys.value = loadKeyFiles() ?? keys.value }
  window.addEventListener('storage', stored)
  onScopeDispose(() => window.removeEventListener('storage', stored))
  /** Another window of the app may have changed what is stored. */
  function change(to: (files: KeyFile[]) => KeyFile[]): void {
    keys.value = to(loadKeyFiles() ?? keys.value)
    saveKeyFiles(keys.value)
  }
  async function start(): Promise<void> {
    const asked = { scope: scope.value, name: name.value.trim() }
    if (asking.value || asked.scope === null || !isNetworkName(asked.name)) return
    asking.value = true
    failure.value = null
    try {
      const file = await startNetwork(transport, asked.scope, asked.name)
      change(files => [...files.filter(({ id }) => id !== file.id), file])
      started.value = file
      changed()
    } catch (reason) {
      failure.value = startFailure(reason as RadioError)
      if (!failure.value) lost.value = [...lost.value.filter(other => other.scope !== asked.scope || other.name !== asked.name), { scope: asked.scope, name: asked.name }]
    }
    finally { asking.value = false }
  }
  /** The person says that the key is in their password manager and its file is gone. */
  function saved(id: string): void { change(files => files.filter(file => file.id !== id)) }
  function forget(item: LostStart): void { lost.value = lost.value.filter(other => other !== item) }
  function show(): void { open.value = true }
  function close(): void {
    if (asking.value) return
    open.value = false; scope.value = null; name.value = ''; started.value = null; failure.value = null
  }
  return reactive({ open, scope, name, asking, failure, lost, started, keys, start, saved, forget, show, close })
}
export type Start = ReturnType<typeof useStart>
