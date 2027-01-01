import { callRadio, RadioError, unreadableMessage, type RadioTransport } from './transport'

/** What a person can start. Radio knows these three scopes and no other. */
export const startScopes = ['personal', 'internal', 'external'] as const
export type StartScope = typeof startScopes[number]

/** Whether Radio takes this as a network's name. */
export function isNetworkName(text: string): boolean { return /^[a-z][a-z0-9-]{0,31}$/.test(text) }

/** Where Radio wrote the recovery key of a network that was started here. The key itself never comes to this screen. */
export interface KeyFile { /** The network's id. */ id: string; name: string; path: string }

/** Starts a network. Its answer is the only one that says where the recovery key is. */
export async function startNetwork(transport: RadioTransport, scope: StartScope, name: string): Promise<KeyFile> {
  const { network, recovery_file: path } = await callRadio(transport, 'network_init', { name, scope })
  const { id, name: called } = (network ?? {}) as Record<string, unknown>
  if (typeof id !== 'string' || typeof called !== 'string' || typeof path !== 'string') throw new RadioError('network_init', 'unreadable', unreadableMessage)
  return { id, name: called, path }
}

/** Why no network was started. */
export type StartFailure = { why: 'full' | 'earlier-key' | 'shared' } | { why: 'refused'; says: string }
/** A start whose answer never came, so nobody can tell whether there is a network. */
export interface LostStart { scope: StartScope; name: string }
const known = new Map<string, StartFailure>([
  ['too many networks; at most 8 besides the personal one', { why: 'full' }],
  ['a recovery key file is waiting to be moved', { why: 'earlier-key' }],
  ['a shared computer founds no network', { why: 'shared' }],
  ['already in a personal network', { why: 'refused', says: 'You have a network of your own computers already.' }],
  ['not a network name', { why: 'refused', says: "Radio doesn't take this name." }],
])
/** Why Radio refused, or null where its answer was lost. */
export function startFailure({ kind, message }: RadioError): StartFailure | null {
  return kind === 'refused' ? known.get(message) ?? { why: 'refused', says: `Radio refused it: ${message}` } : null
}

export const keyFilesKey = 'radio-ui.recovery-keys.v1'
/** Whether a stored entry names a file where Radio writes a recovery key, so nothing else is ever called one. */
function isKeyFile(file: unknown): file is KeyFile {
  const { id, name, path } = (file ?? {}) as Record<string, unknown>
  return typeof id === 'string' && /^[0-9a-f]{64}$/.test(id) && typeof name === 'string' && isNetworkName(name)
    && typeof path === 'string' && (path.endsWith('/recovery.key') || path.endsWith(`/networks/${id}.recovery.key`))
}
/** The key files the person hasn't said are gone, as this app keeps them, or null where it keeps none or they can't be read. */
export function loadKeyFiles(): KeyFile[] | null {
  try {
    const files: unknown = JSON.parse(localStorage.getItem(keyFilesKey) ?? 'null')
    return Array.isArray(files) ? files.filter(isKeyFile) : null
  } catch { return null }
}
export function saveKeyFiles(files: KeyFile[]): void {
  try { localStorage.setItem(keyFilesKey, JSON.stringify(files)) } catch { /* The list in memory remains usable. */ }
}
