import { reactive, ref, watch } from 'vue'
import { isNetworkName, loadKeyFiles, saveKeyFiles, startFailure, startNetwork, type KeyFile, type StartFailure, type StartScope } from '../starting'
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
  /** The network that was just started, until the screen shows its page. */
  const started = ref<KeyFile | null>(null)
  const keys = ref<KeyFile[]>(loadKeyFiles() ?? [])
  watch([scope, name], () => { failure.value = null }, { flush: 'sync' })
  /** Another window of the app may have changed what is stored. */
  function change(to: (files: KeyFile[]) => KeyFile[]): void {
    keys.value = to(loadKeyFiles() ?? keys.value)
    saveKeyFiles(keys.value)
  }
  async function start(): Promise<void> {
    const called = name.value.trim()
    if (asking.value || scope.value === null || !isNetworkName(called)) return
    asking.value = true
    failure.value = null
    try {
      const file = await startNetwork(transport, scope.value, called)
      change(files => [...files.filter(({ id }) => id !== file.id), file])
      started.value = file
      changed()
    } catch (reason) { failure.value = startFailure(reason as RadioError) }
    finally { asking.value = false }
  }
  /** The person says that the key is in their password manager and its file is gone. */
  function saved(id: string): void { change(files => files.filter(file => file.id !== id)) }
  function show(): void { open.value = true }
  function close(): void {
    if (asking.value) return
    open.value = false; scope.value = null; name.value = ''; started.value = null; failure.value = null
  }
  return reactive({ open, scope, name, asking, failure, started, keys, start, saved, show, close })
}
export type Start = ReturnType<typeof useStart>
