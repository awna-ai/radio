import { spawn, type ChildProcess } from 'node:child_process'
import { closeSync, mkdirSync, mkdtempSync, openSync, readFileSync, rmSync, writeFileSync } from 'node:fs'
import { connect } from 'node:net'
import { join } from 'node:path'

type Answer = Record<string, any>

/** The daemon the gate builds and names here. Unset, the live test is skipped, unless the run is strict. */
export const daemon = process.env.RADIO_UI_DAEMON
if (!daemon && process.env.RADIO_STRICT === '1') {
  throw new Error('RADIO_UI_DAEMON does not name a built radio (RADIO_STRICT=1); run scripts/ci-local.sh, which builds it')
}

/** One request to a real socket, framed as CONTRACT.md says: a line of JSON out, a line back, then the end. */
function send(socket: string, op: string, request: Record<string, unknown> = {}): Promise<Answer> {
  return new Promise((resolve, reject) => {
    const link = connect(socket)
    let text = ''
    link.setEncoding('utf8')
    link.setTimeout(10_000, () => link.destroy(new Error(`${op}: no answer in 10 seconds`)))
    link.on('connect', () => link.write(`${JSON.stringify({ ...request, v: 1, op })}\n`))
    link.on('data', (chunk) => { text += chunk })
    link.on('error', reject)
    link.on('end', () => {
      try { resolve(JSON.parse(text)) } catch { reject(new Error(`${op}: the answer is not JSON`)) }
    })
  })
}

export interface LiveRadio {
  /** The home folder it runs in. */
  home: string
  call(op: string, request?: Record<string, unknown>): Promise<Answer>
  /** Leaves the record `radio install` leaves for an app, without its launch agent. */
  recordInstall(app: string): void
  stop(): Promise<void>
  remove(): Promise<void>
}

/** A real `radio serve` in a home of its own, logging where its launch agent would. */
export async function startRadio(binary: string, name: string): Promise<LiveRadio> {
  // Under /tmp because a Unix socket's path has room for about 100 bytes.
  const home = mkdtempSync('/tmp/rd-ui-')
  const state = join(home, '.local/state/radio')
  const socket = join(state, 'radio.sock')
  mkdirSync(state, { recursive: true, mode: 0o700 })
  const logFile = join(state, 'radio.log')
  const log = openSync(logFile, 'a', 0o600)
  let ended: string | null = null
  let child: ChildProcess
  try {
    child = spawn(binary, ['serve', '--name', name], { env: { HOME: home }, stdio: ['ignore', log, log] })
  } finally { closeSync(log) }
  // A run that is cut short never reaches remove().
  const clean = () => { child.kill('SIGKILL'); rmSync(home, { recursive: true, force: true }) }
  process.once('exit', clean)
  const exit = new Promise<void>((resolve) => {
    child.on('error', (error) => { ended = error.message; resolve() })
    child.on('exit', (code, signal) => { ended = `exit ${code ?? signal}`; resolve() })
  })
  const radio: LiveRadio = {
    home,
    call: (op, request) => send(socket, op, request),
    recordInstall(app) {
      mkdirSync(join(state, 'clients'), { recursive: true, mode: 0o700 })
      const record = { app, app_version: '1.0.0', majors: [1], handler: join(home, 'handler'), at: 1 }
      writeFileSync(join(state, 'clients', `${app}.json`), JSON.stringify(record), { mode: 0o600 })
    },
    async stop() { if (ended === null) child.kill('SIGTERM'); await exit },
    async remove() {
      if (ended === null) child.kill('SIGKILL')
      await exit
      process.off('exit', clean)
      clean()
    },
  }
  const deadline = Date.now() + 30_000
  for (;;) {
    try { await radio.call('hello'); return radio } catch (reason) {
      if (ended === null && Date.now() < deadline) { await new Promise((resolve) => setTimeout(resolve, 50)); continue }
      const written = readFileSync(logFile, 'utf8')
      const why = ended ?? (reason as Error).message
      await radio.remove()
      throw new Error(`${binary} did not answer (${why}): ${written}`)
    }
  }
}
