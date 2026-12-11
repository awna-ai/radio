// @vitest-environment node
import { readdirSync, readFileSync } from 'node:fs'
import { join, relative } from 'node:path'
import { expect, it } from 'vitest'

it('leaves styling to the host and renders text without markup', () => {
  const root = join(process.cwd(), 'src')
  function sources(folder: string): string[] {
    return readdirSync(folder, { withFileTypes: true }).flatMap((entry) => {
      const file = join(folder, entry.name)
      return entry.isDirectory() ? sources(file) : /\.(vue|ts)$/.test(entry.name) ? [file] : []
    })
  }
  const files = sources(root).map((file) => relative(root, file)).sort()
  console.info('Source files read:', files.join(', '))
  expect(files).toContain('RadioScreen.vue')
  expect(files).toContain('views/Header.vue')
  expect(files).toContain('views/Rooms.vue')
  expect(files).toContain('views/Panels.vue')
  expect(files).toContain('views/Deliberation.vue')
  expect(files).toContain('views/NewRoom.vue')
  for (const file of files) {
    const text = readFileSync(join(root, file), 'utf8')
    expect(text, file).not.toMatch(/v-html|innerHTML/i)
    if (file === 'views/RadioMark.vue') continue
    expect(text, file).not.toMatch(/<style| style=|:style=|#(?:[a-f0-9]{8}|[a-f0-9]{6}|[a-f0-9]{4}|[a-f0-9]{3})\b|(?:rgb|rgba|hsl|hsla)\(/i)
  }
})
