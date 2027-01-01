// @vitest-environment node
import { readdirSync, readFileSync } from 'node:fs'
import { join } from 'node:path'
import { describe, expect, it } from 'vitest'
import { fixtureTransport, refused } from './fake-transport'
import { screenFields, screenOps, screenSection } from './screen-ops'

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

  it('lets an app forward these fields and no other: a wider list is a decision, not a slip', () => {
    expect(Object.entries(screenFields).map(([op, fields]) => [op, ...fields].join(' ')).sort()).toEqual([
      'about', 'code_create ttl', 'code_revoke id', 'computer_accept computer', 'computer_block computer', 'computer_list',
      'computer_remove computer', 'computer_trust computer', 'create_room room title network', 'deliberation_result room networks',
      'deliberation_state room networks', 'deliveries app after limit', 'list_rooms limit after networks', 'log_read after limit', 'network_code_create network ttl uses', 'network_code_list network', 'network_code_revoke network id', 'network_computer_accept network computer', 'network_computer_block network computer', 'network_computer_list network', 'network_direct_set network port', 'network_forget network',
      'network_init name scope', 'network_join code name', 'network_leave network', 'network_left_delete network', 'network_left_list limit', 'network_link_accept network computer entry', 'network_link_decline network computer entry',
      'network_link_list network', 'network_link_mark network entry scope', 'network_link_request network other', 'network_link_unlink network entry', 'network_list',
      'network_name_set network name', 'network_participant_list network after limit', 'network_relay_known url known', 'network_relay_list network', 'network_scope_set network scope', 'network_vouch network computer name', 'network_vouch_remove network computer', 'network_work_together_set network on', 'outbox_approve id body leak_check as', 'outbox_decline id', 'outbox_list', 'post room author body networks network',
      'quote_post from from_network messages result room network author note assistants_may_read', 'read room since limit reader networks', 'status room networks',
    ])
  })

  it('is what every test holds the screen to', async () => {
    const fake = fixtureTransport()
    await fake.call('post', { room: 'garden', networks: true })
    await fake.call('post', { room: 'garden', network: 'a' })
    await fake.call('create_room', { room: 'garden', networks: true })
    await fake.call('quote_post', { from: 'swap', messages: [1], room: 'garden' })
    await fake.call('quote_post', { from: 'swap', from_network: null, messages: [1], room: 'garden' })
    await fake.call('quote_post', { from: 'swap', from_network: 'a', room: 'garden' })
    await fake.call('quote_post', { from: 'swap', from_network: 'a', messages: [1], result: true, room: 'garden' })
    await fake.call('quote_post', { from: 'swap', from_network: 'a', result: false, room: 'garden' })
    await fake.call('quote_post', { from: 'swap', from_network: 'a', messages: null, room: 'garden' })
    await fake.call('quote_post', { from: 'swap', from_network: 'a', messages: [1], result: false, room: 'garden' })
    await fake.call('quote_post', { from: 'swap', from_network: 'a', messages: [1], room: 'garden' })
    await fake.call('quote_post', { from: 'swap', from_network: 'a', result: true, room: 'garden' })
    await fake.call('outbox_approve', { id: 'a', body: 'Edited' })
    await fake.call('hello')
    expect(refused.splice(0)).toEqual(['post with networks alone', 'post with network alone', 'create_room with networks', ...Array(2).fill('quote_post without from_network'),
      ...Array(5).fill('quote_post without exactly one of messages and result'), 'outbox_approve with body alone', 'hello'])
    expect(read('vitest.config.ts')).toContain("setupFiles: ['test/allowlist.ts']")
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
