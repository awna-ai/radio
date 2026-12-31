import type { RadioTransport } from '../src/transport'
import { refusal } from './screen-ops'

type Fixture = { request: { op: string }; response: Record<string, unknown> }
const files = import.meta.glob<Fixture>('../../contract/v1/*.json', { eager: true, import: 'default' })
const fixtures = Object.entries(files).sort(([a], [b]) => a.localeCompare(b)).map(([, fixture]) => fixture)

function replacePlaceholders(value: unknown): unknown {
  if (value === '<time>') return 1700000000
  if (value === '<string>') return '0.0.0'
  if (value === '<network>') return 'home'
  if (Array.isArray(value)) return value.map(replacePlaceholders)
  if (value !== null && typeof value === 'object') {
    return Object.fromEntries(Object.entries(value).map(([key, entry]) => [key, replacePlaceholders(entry)]))
  }
  return value
}

export function fixture(name: string): Record<string, any> {
  const entry = files[`../../contract/v1/${name}.json`]
  if (!entry) throw new Error(`no fixture ${name}`)
  return replacePlaceholders(entry.response) as Record<string, any>
}

/** Requests an app that follows the README would have refused. */
export const refused: string[] = []

type Answer = Record<string, unknown> | 'unreachable'
/** Asked for every network's rooms, Radio says where each one is. */
function placed(answer: Record<string, unknown>, op: string, request: Record<string, unknown> | undefined): Record<string, unknown> {
  if (op !== 'list_rooms' || !request?.networks || !Array.isArray(answer.rooms)) return answer
  return { ...answer, rooms: answer.rooms.map(room => ({ network: 'local', scope: 'local', ...room })) }
}
/** Whether a request is for this computer's own rooms: each poll asks for them once. */
export function ownRooms({ op, request }: { op: string; request?: Record<string, unknown> }): boolean { return op === 'list_rooms' && !request?.networks }
/** Answers no fixture of the contract holds yet, written by hand from CONTRACT.md: nothing here fails when the daemon's own answer changes. */
const plainAnswers: Record<string, (request: Record<string, unknown> | undefined) => Answer> = {
  network_relay_list: request => ({ ok: true, network: { id: request?.network, relays: [], relay_weights: [] } }),
}
export function fixtureTransport(overrides: Record<string, Answer | ((request: Record<string, unknown> | undefined) => Answer | Promise<Answer>)> = {}) {
  const calls: { op: string; request: Record<string, unknown> | undefined }[] = []
  const transport: RadioTransport = {
    async call(op, request) {
      calls.push({ op, request })
      const reason = refusal(op, request)
      if (reason !== null) refused.push(reason)
      if (Object.hasOwn(overrides, op)) {
        const override = overrides[op]
        const answer = await (typeof override === 'function' ? override(request) : override)
        if (answer === 'unreachable') throw new Error('unreachable')
        return placed(structuredClone(answer), op, request)
      }
      const matches = fixtures.filter((fixture) => fixture.request.op === op)
      const fixture = matches.find((fixture) => fixture.response.ok === true) ?? matches[0]
      if (!fixture && Object.hasOwn(plainAnswers, op)) return plainAnswers[op]!(request)
      if (!fixture) throw new Error(`no fixture for ${op}`)
      return placed(replacePlaceholders(fixture.response) as Record<string, unknown>, op, request)
    },
  }
  return { ...transport, calls }
}
