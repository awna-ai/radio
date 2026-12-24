// @vitest-environment node
import { readdirSync, readFileSync } from 'node:fs'
import { join } from 'node:path'
import { describe, expect, it } from 'vitest'
import { screenOps, screenSection } from './screen-ops'

const read = (path: string) => readFileSync(join(process.cwd(), path), 'utf8')

// An app copies this section, so a wrong op or pin in it is a wrong op or pin in the app.
describe('the README’s section for an app that mounts the screen', () => {
  it('lists each op the screen calls, and no other', () => {
    const known: string[] = JSON.parse(read('../contract/v1/01-hello.json')).response.ops
    // people.ts names kinds of message, two of which are also ops the screen never calls.
    const sources = readdirSync('src', { recursive: true, encoding: 'utf8' })
      .filter((file) => /\.(vue|ts)$/.test(file) && file !== 'people.ts').map((file) => read(join('src', file))).join('\n')
    const called = known.filter((op) => sources.includes(`'${op}'`))
    expect(called).toContain('computer_trust')
    expect([...screenOps].sort()).toEqual(called.sort())
  })

  it('pins the git packages where this package’s own tests do', () => {
    const { devDependencies } = JSON.parse(read('package.json'))
    for (const name of ['awna-app-ui', 'tabler-vue']) {
      expect(screenSection).toContain(`"${name}": "${devDependencies[name]}"`)
    }
    const allowed = read('pnpm-workspace.yaml').split('\n').find((line) => line.startsWith('  tabler-vue@'))
    expect(allowed).toBeDefined()
    expect(screenSection).toContain(`\nallowBuilds:\n${allowed}\n`)
  })
})
