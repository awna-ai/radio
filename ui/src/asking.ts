import { readParticipant, type Participant } from './quotes'
import { callRadio, RadioError, unreadableMessage, type RadioTransport } from './transport'

/** Somebody who asked to join a network with a code made on this computer, by their key there. */
export interface Asking { key: string; participant: Participant; /** This computer said no, which it can take back. */ refused: boolean }
/** Those who asked here and aren't in, the ones that wait first. A code only brings people to the computer that made it, so other computers list others. */
export async function readAsking(transport: RadioTransport, network: string): Promise<Asking[]> {
  const op = 'network_computer_list'
  const { computers } = await callRadio(transport, op, { network })
  const unreadable = () => new RadioError(op, 'unreadable', unreadableMessage)
  if (!Array.isArray(computers)) throw unreadable()
  const asking: Asking[] = []
  for (const entry of computers) {
    if (entry === null || typeof entry !== 'object' || typeof entry.id !== 'string' || typeof entry.state !== 'string') throw unreadable()
    // Only one who asked and isn't in has a participant here.
    if (!['pending', 'blocked'].includes(entry.state) || entry.participant === undefined) continue
    const participant = readParticipant(entry.participant)
    if (participant === null) throw unreadable()
    asking.push({ key: entry.id, participant, refused: entry.state === 'blocked' })
  }
  return asking.sort((a, b) => Number(a.refused) - Number(b.refused))
}

/** Radio let them in, and goes on telling the network's other computers by itself. */
const stillTelling = 'still telling the other computers; check network_computer_list later'
export async function letIn(transport: RadioTransport, network: string, computer: string): Promise<void> {
  try { await callRadio(transport, 'network_computer_accept', { network, computer }) } catch (reason) {
    if ((reason as RadioError).message !== stillTelling) throw reason
  }
}
/** Says no to one who waits, on this computer only. Their Radio hears it when it next asks. */
export async function refuseToLetIn(transport: RadioTransport, network: string, computer: string): Promise<void> { await callRadio(transport, 'network_computer_block', { network, computer }) }

/** Signs that a computer's name is right. `name` is the one the person was shown: Radio signs nothing when it is another by now. */
export async function vouchFor(transport: RadioTransport, network: string, computer: string, name: string): Promise<void> { await callRadio(transport, 'network_vouch', { network, computer, name }) }
export async function takeBackVouch(transport: RadioTransport, network: string, computer: string): Promise<void> { await callRadio(transport, 'network_vouch_remove', { network, computer }) }

/** The most people one code lets ask. */
export const usesMost = 1000
/** How long a code can work, in seconds. */
export const lifetimes = [{ ttl: 1800, words: '30 minutes' }, { ttl: 14_400, words: '4 hours' }, { ttl: 86_400, words: '24 hours' }]
/** A code as Radio gives it, once. Radio keeps only a fingerprint of it. */
export interface MadeCode { id: string; text: string; expiresAt: number }
export async function makeCode(transport: RadioTransport, network: string, ttl: number, uses: number): Promise<MadeCode> {
  const answer = await callRadio(transport, 'network_code_create', { network, ttl, uses })
  if (typeof answer.code !== 'string' || typeof answer.code_id !== 'string' || typeof answer.expires_at !== 'number' || !Number.isFinite(answer.expires_at)) {
    // Nobody would see it, and it would work all the same.
    if (typeof answer.code_id === 'string') void cancelCode(transport, network, answer.code_id).catch(() => {})
    throw new RadioError('network_code_create', 'unreadable', unreadableMessage)
  }
  return { id: answer.code_id, text: answer.code, expiresAt: answer.expires_at }
}
/** A code that still works, without its text. `name` is what whoever made it called it. */
export interface OpenCode { id: string; name?: string; expiresAt: number; uses: number }
export async function readCodes(transport: RadioTransport, network: string): Promise<OpenCode[]> {
  const { codes } = await callRadio(transport, 'network_code_list', { network })
  const unreadable = () => new RadioError('network_code_list', 'unreadable', unreadableMessage)
  if (!Array.isArray(codes)) throw unreadable()
  return codes.map((code): OpenCode => {
    if (code === null || typeof code !== 'object' || typeof code.id !== 'string' || (code.name !== undefined && code.name !== null && typeof code.name !== 'string')
      || typeof code.expires_at !== 'number' || !Number.isFinite(code.expires_at) || !Number.isSafeInteger(code.uses)) throw unreadable()
    return { id: code.id, expiresAt: code.expires_at, uses: code.uses, ...(typeof code.name === 'string' ? { name: code.name } : {}) }
  })
}
export async function cancelCode(transport: RadioTransport, network: string, id: string): Promise<void> { await callRadio(transport, 'network_code_revoke', { network, id }) }

/** How long a code still works, rounded up to whole minutes or hours. */
export function runsOutWords(seconds: number): string {
  const minutes = Math.max(1, Math.ceil(seconds / 60))
  const [count, unit] = minutes < 60 ? [minutes, 'minute'] : [Math.ceil(minutes / 60), 'hour']
  return `Runs out in ${count} ${unit}${count === 1 ? '' : 's'}.`
}
