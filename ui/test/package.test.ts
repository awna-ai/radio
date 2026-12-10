// @vitest-environment node
// It reads the manifest from disk, which needs a file URL; the browser stand-in gives none.
import { readFileSync } from 'node:fs'
import { stripTypeScriptTypes } from 'node:module'
import { describe, expect, it } from 'vitest'

const manifest = JSON.parse(readFileSync(new URL('../package.json', import.meta.url), 'utf8'))

// An app installs this package from git, so anything it runs at install runs on that app's computer.
describe('the package an app installs', () => {
  it('uses only erasable TypeScript in its transport', () => {
    const source = readFileSync(new URL('../src/transport.ts', import.meta.url), 'utf8')
    expect(() => stripTypeScriptTypes(source)).not.toThrow()
  })

  it('runs no script but its own tests', () => {
    expect(Object.keys(manifest.scripts)).toEqual(['test'])
  })

  it('locks both git dependencies to the commits that were reviewed', () => {
    const lock = readFileSync(new URL('../pnpm-lock.yaml', import.meta.url), 'utf8')
    expect([...lock.matchAll(/gitHosted: true/g)]).toHaveLength(2)
    const packages = lock.split('\npackages:\n')[1].split('\nsnapshots:\n')[0]
    const pins = {
      'awna-app-ui': 'https://codeload.github.com/awna-ai/kit/tar.gz/d09b30304c86ca083ecbed6ac6d09bc1b84cd2f7#path:ui',
      'tabler-vue': 'https://codeload.github.com/awna-ai/tabler-vue/tar.gz/41a17ee9396a343edf9ca4cf247a47f387edc4c3#path:packages/tabler-vue',
    }
    for (const [name, url] of Object.entries(pins)) {
      expect(packages).toContain(`\n  ${name}@${url}:\n`)
    }
    const urls = [...lock.matchAll(/https:\/\/codeload\.github\.com\/[^\s(){},"']+/g)]
      .map(([url]) => url.replace(/:$/, ''))
    const allowed = Object.values(pins).flatMap((url) => [url, url.split('#')[0]])
    expect([...new Set(urls)].sort()).toEqual(allowed.sort())
  })

  it('keeps the install settings that refuse build scripts and too-new releases', () => {
    const settings = readFileSync(new URL('../pnpm-workspace.yaml', import.meta.url), 'utf8')
      .split('\n')
      .filter((line) => line.trim() !== '' && !line.trimStart().startsWith('#'))
    expect(settings).toEqual(['minimumReleaseAge: 1440', 'strictDepBuilds: true', 'allowBuilds:', '  tabler-vue@https://codeload.github.com/awna-ai/tabler-vue/tar.gz/41a17ee9396a343edf9ca4cf247a47f387edc4c3#path:packages/tabler-vue: true'])
  })

  it('ships only its sources', () => {
    expect(manifest.files).toEqual(['src'])
    expect(manifest.exports).toEqual({ '.': './src/index.ts', './package.json': './package.json' })
  })

  it('brings in nothing but its peers, which the app already has', () => {
    expect(manifest.dependencies).toBeUndefined()
    expect(manifest.optionalDependencies).toBeUndefined()
    expect(manifest.bundleDependencies).toBeUndefined()
    expect(manifest.bundledDependencies).toBeUndefined()
    expect(manifest.peerDependencies).toEqual({ '@tabler/icons-vue': '^3.0.0', 'awna-app-ui': '>=0.1.1 <0.2', 'tabler-vue': '>=0.1.0 <0.2', vue: '^3.5.0' })
  })

  it('names no package manager, so the gate installs it with the pnpm whose version it checked', () => {
    expect(manifest.packageManager).toBeUndefined()
    expect(manifest.devEngines).toBeUndefined()
  })
})
