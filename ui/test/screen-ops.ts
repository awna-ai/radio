import { readFileSync } from 'node:fs'
import { join } from 'node:path'

const readme = readFileSync(join(process.cwd(), '../README.md'), 'utf8')

/** The README's section for an app that mounts the screen. */
export const screenSection = readme.split('\n### A screen for your app\n')[1]?.split('\n### ')[0] ?? ''

/** The ops that section tells an app to forward: the op column of its table. */
export const screenOps = [...screenSection.matchAll(/^\| `([a-z_]+)` \|/gm)].map(([, op]) => op)
