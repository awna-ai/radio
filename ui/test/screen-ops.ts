import { readFileSync } from 'node:fs'
import { join } from 'node:path'

const readme = readFileSync(join(process.cwd(), '../README.md'), 'utf8')

/** The README's section for an app that mounts the screen. */
export const screenSection = readme.split('\n### A screen for your app\n')[1]?.split('\n### ')[0] ?? ''

/** What that section tells an app to forward: each op of its table, with the fields it may carry. */
export const screenFields: Record<string, string[]> = Object.fromEntries(
  [...screenSection.matchAll(/^\| `([a-z_]+)` \| ([^|]*) \|/gm)]
    .map(([, op, fields]) => [op, [...fields.matchAll(/`([a-z_]+)`/g)].map(([, field]) => field)]),
)
export const screenOps = Object.keys(screenFields)

/** What an app that follows the section refuses in this request, or null when it forwards it. */
export function refusal(op: string, request: Record<string, unknown> = {}): string | null {
  if (!Object.hasOwn(screenFields, op)) return op
  const extra = Object.keys(request).filter((field) => !screenFields[op].includes(field))
  if (extra.length) return `${op} with ${extra.join(', ')}`
  const [networks, network] = ['networks', 'network'].map((field) => Object.hasOwn(request, field))
  return op === 'post' && networks !== network ? `post with ${networks ? 'networks' : 'network'} alone` : null
}
