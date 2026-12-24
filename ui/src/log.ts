import { callRadio, RadioError, unreadableMessage, type RadioTransport } from './transport'

export function formatLogLine(line: string, now: number): string {
  const match = /^(\d{4}-\d{2}-\d{2}T\d{2}:\d{2}:\d{2}Z) (.*)$/.exec(line)
  if (!match) return line
  const date = new Date(match[1]!); const today = new Date(now * 1000)
  if (!Number.isFinite(date.getTime())) return line
  const time = date.toLocaleTimeString(undefined, { hour: '2-digit', minute: '2-digit', second: '2-digit', hourCycle: 'h23' })
  const prefix = date.toDateString() === today.toDateString() ? '' : `${date.toLocaleDateString(undefined, { month: 'short', day: 'numeric' })} `
  return `${prefix}${time}  ${match[2]}`
}

export function isProblem(line: string): boolean {
  // This reads Radio's own wording; use a level field if Radio ever writes one.
  const event = line.split(/ \w+=/, 1)[0]!
  const fields = line.matchAll(/ (\w+)=(?:"(?:\\.|[^"\\])*"|[^\s]*)/g)
  return [...fields].some(field => field[1] === 'error') || /\b(?:failed|refused|unanswered|unavailable|off|held|not started|no longer)\b/.test(event)
}

export interface LogPage { lines: string[]; cursor: number; more: boolean; reset: boolean }
export async function readLog(transport: RadioTransport, after?: number): Promise<LogPage> {
  const { log } = await callRadio(transport, 'log_read', after === undefined ? { limit: 200 } : { after, limit: 200 })
  if (!log || typeof log !== 'object' || Array.isArray(log)) throw new RadioError('log_read', 'unreadable', unreadableMessage)
  const page = log as Record<string, unknown>
  if (!Array.isArray(page.lines) || page.lines.some(line => typeof line !== 'string')
    || !Number.isSafeInteger(page.cursor) || (page.cursor as number) < 0 || typeof page.more !== 'boolean' || typeof page.reset !== 'boolean') {
    throw new RadioError('log_read', 'unreadable', unreadableMessage)
  }
  return { lines: page.lines as string[], cursor: page.cursor as number, more: page.more, reset: page.reset }
}
