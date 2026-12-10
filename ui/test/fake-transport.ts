import type { RadioTransport } from '../src/transport'

type Fixture = { request: { op: string }; response: Record<string, unknown> }
const files = import.meta.glob<Fixture>('../../contract/v1/*.json', { eager: true, import: 'default' })
const fixtures = Object.entries(files).sort(([a], [b]) => a.localeCompare(b)).map(([, fixture]) => fixture)

function replacePlaceholders(value: unknown): unknown {
  if (value === '<time>') return '2026-01-01T00:00:00Z'
  if (value === '<string>') return '0.0.0'
  if (value === '<network>') return 'home'
  if (Array.isArray(value)) return value.map(replacePlaceholders)
  if (value !== null && typeof value === 'object') {
    return Object.fromEntries(Object.entries(value).map(([key, entry]) => [key, replacePlaceholders(entry)]))
  }
  return value
}

export function fixtureTransport(overrides: Record<string, Record<string, unknown> | 'unreachable'> = {}) {
  const calls: { op: string; request: Record<string, unknown> | undefined }[] = []
  const transport: RadioTransport = {
    async call(op, request) {
      calls.push({ op, request })
      if (Object.hasOwn(overrides, op)) {
        if (overrides[op] === 'unreachable') throw new Error('unreachable')
        return structuredClone(overrides[op])
      }
      const matches = fixtures.filter((fixture) => fixture.request.op === op)
      const fixture = matches.find((fixture) => fixture.response.ok === true) ?? matches[0]
      if (!fixture) throw new Error(`no fixture for ${op}`)
      return replacePlaceholders(fixture.response)
    },
  }
  return { ...transport, calls }
}
