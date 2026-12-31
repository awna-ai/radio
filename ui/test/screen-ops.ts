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
  if (op === 'outbox_approve' && Object.hasOwn(request, 'body') !== Object.hasOwn(request, 'leak_check')) return `outbox_approve with ${Object.hasOwn(request, 'body') ? 'body' : 'leak_check'} alone`
  const [networks, network] = ['networks', 'network'].map((field) => Object.hasOwn(request, field))
  if (op === 'quote_post') {
    if (typeof request.from_network !== 'string') return 'quote_post without from_network'
    const { messages, result } = request
    const [some, whole] = [Array.isArray(messages) && messages.every(Number.isInteger), result === true]
    if (some === whole || (whole ? messages : result) !== undefined) return 'quote_post without exactly one of messages and result'
  }
  return op === 'post' && networks !== network ? `post with ${networks ? 'networks' : 'network'} alone` : null
}
