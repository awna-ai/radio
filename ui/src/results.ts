import { local } from './networks'
import { callRoom } from './rooms'
import { RadioError, unreadableMessage, type RadioTransport } from './transport'

type Answer = string[] | string | null
export interface PanelResult {
  outcome: string
  answer: Answer
  groups: { members: string[]; weight: number; answer: Answer }[]
  dissent: { member: string; holdout: boolean; objections: string }[]
  rounds: number
  markdown: string
}
function object(value: unknown): value is Record<string, unknown> { return value !== null && typeof value === 'object' && !Array.isArray(value) }
function strings(value: unknown): value is string[] { return Array.isArray(value) && value.every(item => typeof item === 'string') }
function validAnswer(value: unknown): value is Answer { return value === null || typeof value === 'string' || strings(value) }
function unreadable(): never { throw new RadioError('deliberation_result', 'unreadable', unreadableMessage) }
export async function readResult(transport: RadioTransport, room: string, network = local): Promise<PanelResult | null> {
  let response: Record<string, unknown>
  try { response = await callRoom(transport, 'deliberation_result', { room }, network) }
  catch (error) {
    if (error instanceof RadioError && error.kind === 'refused' && error.message === 'no round has finished yet') return null
    throw error
  }
  const result = response.result
  if (!object(result) || typeof result.outcome !== 'string' || !validAnswer(result.answer) || !Array.isArray(result.groups)
    || !Array.isArray(result.dissent) || !object(result.trajectory) || typeof result.trajectory.rounds !== 'number'
    || !Number.isInteger(result.trajectory.rounds) || result.trajectory.rounds < 0 || typeof response.markdown !== 'string') return unreadable()
  const groups = result.groups.map(group => {
    if (!object(group) || !strings(group.members) || typeof group.weight !== 'number' || !Number.isFinite(group.weight) || !validAnswer(group.answer)) return unreadable()
    return { members: group.members, weight: group.weight, answer: group.answer }
  })
  const dissent = result.dissent.map(entry => {
    if (!object(entry) || typeof entry.member !== 'string' || typeof entry.holdout !== 'boolean' || typeof entry.objections !== 'string') return unreadable()
    return { member: entry.member, holdout: entry.holdout, objections: entry.objections }
  })
  return { outcome: result.outcome, answer: result.answer, groups, dissent, rounds: result.trajectory.rounds, markdown: response.markdown }
}
