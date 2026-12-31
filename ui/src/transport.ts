import { defineBackend } from 'awna-app-ui'

/** The host forwards one socket request and resolves to Radio's parsed answer, ok included.
 * It rejects only when it cannot reach Radio at all. */
export interface RadioTransport {
  call(op: string, request?: Record<string, unknown>): Promise<unknown>
}

/** The host provides its transport with radioTransport.provideBackend(transport, app). */
export const radioTransport = defineBackend<RadioTransport>('radio-ui transport')

export type RadioErrorKind = 'unreachable' | 'refused' | 'unreadable'

export class RadioError extends Error {
  readonly op: string
  readonly kind: RadioErrorKind

  constructor(op: string, kind: RadioErrorKind, message: string) {
    super(message)
    this.op = op
    this.kind = kind
    this.name = 'RadioError'
  }
}

export const unreadableMessage = 'Radio sent an answer this screen cannot read'

function isObject(value: unknown): value is Record<string, unknown> {
  if (value === null || typeof value !== 'object') return false
  const prototype = Object.getPrototypeOf(value)
  return prototype === Object.prototype || prototype === null
}

function isNullableString(value: unknown): value is string | null {
  return value === null || typeof value === 'string'
}

export async function callRadio(
  transport: RadioTransport,
  op: string,
  request?: Record<string, unknown>,
): Promise<Record<string, unknown>> {
  let answer: unknown
  try {
    answer = await transport.call(op, request)
  } catch {
    throw new RadioError(op, 'unreachable', 'Radio is not reachable')
  }
  if (!isObject(answer) || typeof answer.ok !== 'boolean') {
    throw new RadioError(op, 'unreadable', unreadableMessage)
  }
  if (!answer.ok) {
    throw new RadioError(op, 'refused', typeof answer.error === 'string' ? answer.error : 'Radio refused the request')
  }
  return answer
}

export interface AboutApp {
  app: string
  appVersion: string | null
  members: number | null
}

export interface About {
  state: string
  startedAt: number
  version: string
  name: string | null
  installedBy: string | null
  installedVersion: string | null
  apps: AboutApp[]
}

export async function readAbout(transport: RadioTransport): Promise<About> {
  const { about } = await callRadio(transport, 'about')
  if (!isObject(about) || typeof about.state !== 'string' || typeof about.started_at !== 'number' || !Number.isFinite(about.started_at)
    || typeof about.version !== 'string' || (about.name !== undefined && !isNullableString(about.name)) || !isNullableString(about.installed_by)
    || !isNullableString(about.installed_version) || !Array.isArray(about.apps)) {
    throw new RadioError('about', 'unreadable', unreadableMessage)
  }
  const apps = about.apps.map((entry): AboutApp => {
    if (!isObject(entry) || typeof entry.app !== 'string'
      || (entry.app_version !== undefined && !isNullableString(entry.app_version))
      || (entry.members !== undefined && entry.members !== null && !(typeof entry.members === 'number' && Number.isSafeInteger(entry.members) && entry.members >= 0))) {
      throw new RadioError('about', 'unreadable', unreadableMessage)
    }
    return { app: entry.app, appVersion: entry.app_version ?? null, members: entry.members ?? null }
  })
  return {
    state: about.state,
    startedAt: about.started_at,
    version: about.version,
    name: about.name || null,
    installedBy: about.installed_by,
    installedVersion: about.installed_version,
    apps,
  }
}

/** The latest time a JavaScript Date can hold, in seconds: a later `last_seen` could not be drawn. */
const latestDate = 8.64e12

export interface Computer {
  id: string
  name: string | null
  state: string
  trusted: boolean
  invitedBy: string | null
  lastSeen: number | null
  /** Whether it says it is a shared computer. Not a word that it isn't: one with an older Radio says nothing. */
  shared: boolean
}

/** Radio's refusal while this computer is in no network of the person's: a new one, or one that was removed. */
export const noNetwork = 'not in a fleet'

export async function readComputers(transport: RadioTransport): Promise<Computer[]> {
  const { computers } = await callRadio(transport, 'computer_list')
  if (!Array.isArray(computers)) throw new RadioError('computer_list', 'unreadable', unreadableMessage)
  return computers.map((entry): Computer => {
    if (!isObject(entry) || typeof entry.id !== 'string' || typeof entry.state !== 'string'
      || (entry.name !== undefined && !isNullableString(entry.name))
      || (entry.invited_by !== undefined && !isNullableString(entry.invited_by))
      || (entry.trusted !== undefined && typeof entry.trusted !== 'boolean')
      || (entry.last_seen !== undefined && entry.last_seen !== null && !(typeof entry.last_seen === 'number' && entry.last_seen >= 0 && entry.last_seen <= latestDate))) {
      throw new RadioError('computer_list', 'unreadable', unreadableMessage)
    }
    return { id: entry.id, name: entry.name ?? null, state: entry.state, trusted: entry.trusted ?? false, invitedBy: entry.invited_by ?? null, lastSeen: entry.last_seen ?? null, shared: entry.shared === true }
  })
}
