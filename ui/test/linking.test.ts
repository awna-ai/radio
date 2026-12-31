// @vitest-environment node
import { readdirSync, readFileSync } from 'node:fs'
import { join } from 'node:path'
import { expect, it } from 'vitest'
import { linkRefusalWords, said } from '../src/linking'
import { RadioError } from '../src/transport'

const crates = join(process.cwd(), '../crates')
const sources = readdirSync(crates, { recursive: true, encoding: 'utf8' }).filter(file => /^radio(-link)?\/src\/.*\.rs$/.test(file) && !file.includes('test'))
  .map(file => readFileSync(join(crates, file), 'utf8')).join('\n')

// A word Radio changes would show as its own from then on, so each is held to the daemon's source.
it.each([...said.keys()])('knows “%s” as Radio says it', message => {
  expect(sources).toContain(`"${message}"`)
  expect(linkRefusalWords(new RadioError('network_link_request', 'refused', message), { kind: 'ask', other: 'b' }, 'makers')).not.toContain(message)
})
