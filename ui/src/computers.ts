import { callRadio, RadioError, unreadableMessage, type RadioTransport } from './transport'
export interface Delivery {
  id: number
  computer: string
  key: string
  name: string
  network: string
  scope: string
  size: number
  at: number
}
export async function readDeliveries(transport: RadioTransport, app: string, after: number): Promise<Delivery[]> {
  const { deliveries } = await callRadio(transport, 'deliveries', { app, after, limit: 500 })
  if (!Array.isArray(deliveries)) throw new RadioError('deliveries', 'unreadable', unreadableMessage)
  return deliveries.map((entry): Delivery => {
    if (!entry || typeof entry !== 'object' || !Number.isSafeInteger(entry.id) || entry.id < 0
      || !Number.isSafeInteger(entry.size) || entry.size < 0 || typeof entry.at !== 'number' || !Number.isFinite(entry.at)
      || ['computer', 'key', 'name', 'network', 'scope'].some(key => typeof entry[key] !== 'string')) {
      throw new RadioError('deliveries', 'unreadable', unreadableMessage)
    }
    return { id: entry.id, computer: entry.computer, key: entry.key, name: entry.name, network: entry.network, scope: entry.scope, size: entry.size, at: entry.at }
  })
}
export function formatSize(size: number): string {
  if (size < 1024) return `${size} B`
  if (size < 1048576) return `${Math.max(1, Math.round(size / 1024))} KB`
  return `${(size / 1048576).toFixed(1)} MB`
}
