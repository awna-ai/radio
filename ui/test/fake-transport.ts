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
        return structuredClone(answer)
      }
      const matches = fixtures.filter((fixture) => fixture.request.op === op)
      const fixture = matches.find((fixture) => fixture.response.ok === true) ?? matches[0]
      if (!fixture) throw new Error(`no fixture for ${op}`)
      return replacePlaceholders(fixture.response)
    },
  }
  return { ...transport, calls }
}
