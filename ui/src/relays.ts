import { refusalWords } from './refusals'
import { callRadio, RadioError, unreadableMessage, type RadioTransport } from './transport'

function addresses(op: string, value: unknown): string[] {
  if (!Array.isArray(value) || value.some(item => typeof item !== 'string')) throw new RadioError(op, 'unreadable', unreadableMessage)
  return value
}
/** The addresses of the relays that an internal or external network's record names. */
export async function readRelays(transport: RadioTransport, network: string): Promise<string[]> {
  const { network: row } = await callRadio(transport, 'network_relay_list', { network })
  return addresses('network_relay_list', (row as { relays?: unknown } | null | undefined)?.relays)
}
/** The relays marked on this computer as the person's or their household's, by `relayMark`. */
export async function readRelayMarks(transport: RadioTransport): Promise<Set<string>> {
  const { known_relays: marks } = await callRadio(transport, 'network_relay_known')
  return new Set(addresses('network_relay_known', marks))
}
/** The address Radio keeps a relay's mark under: one without a path gets a slash, and nothing else changes. */
export function relayMark(url: string): string { return /^https:\/\/[^/]+$/.test(url) ? `${url}/` : url }

/** Asks to mark a relay, or to take its mark off. Radio changes nothing before the person says so in its own alert. */
export async function askRelayMark(transport: RadioTransport, url: string, known: boolean): Promise<void> {
  const { confirming } = await callRadio(transport, 'network_relay_known', { url, known })
  // Radio only says that it asks. An answer without that is of a Radio that changed it at once, so it is no answer here.
  if (confirming !== true) throw new RadioError('network_relay_known', 'unreadable', unreadableMessage)
}

const said = new Map<string, string>([
  ['that change already waits for confirmation', 'Radio is asking you about this relay already. Answer its own alert first.'],
  ["this computer cannot show Radio's confirmation", "Radio can't ask you on this computer, so this changes only with the radio command, while Radio is stopped."],
  ["a shared computer's marks change only at its own command line", 'This is a shared computer, so this changes only at its own command line.'],
  ['at most 64 relays are marked', 'You have marked 64 relays, the most Radio keeps. Take the mark off another one first.'],
])
/** What a person reads when Radio didn't ask them about a mark. */
export function relayMarkWords(reason: unknown): string {
  const { kind, message } = reason as RadioError
  // Radio may have taken a request that it didn't answer in time.
  if (kind === 'unreachable') return "Radio didn't answer. It may still ask you in its own alert. See whether the mark changed before you try again."
  if (kind === 'unreadable') return "Radio's answer couldn't be read. See whether the mark changed before you try again."
  return said.get(message) ?? refusalWords(message, '')
}
