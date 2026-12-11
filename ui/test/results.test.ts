import { expect, it } from 'vitest'
import { readResult } from '../src/results'
import { readPanel } from '../src/rooms'
import { fixture, fixtureTransport } from './fake-transport'
it('reads the recorded result and its markdown', async () => {
  const answer = fixture('50-deliberation_result')
  expect(await readResult(fixtureTransport(), 'council')).toEqual({ outcome: 'agreed', answer: ['oak', 'elm'], groups: answer.result.groups, dissent: [], rounds: 1, markdown: answer.markdown })
})
it('treats an unfinished round as no result and preserves other refusals', async () => {
  expect(await readResult(fixtureTransport({ deliberation_result: fixture('48-deliberation_result_no_round') }), 'council')).toBeNull()
  await expect(readResult(fixtureTransport({ deliberation_result: { ok: false, error: 'no such room' } }), 'council')).rejects.toMatchObject({ kind: 'refused' })
})
it('rejects unreadable result fields', async () => {
  const mutations = [ (r: any) => { r.result.trajectory.rounds = '1' }, (r: any) => { r.result.groups[0].members = [1] }, (r: any) => { r.result.answer = [1] }, (r: any) => { r.markdown = null }, (r: any) => { r.result.dissent = [{ member: 'fern', holdout: 'yes', objections: '' }] } ]
  for (const mutate of mutations) {
    const answer = fixture('50-deliberation_result'); mutate(answer)
    await expect(readResult(fixtureTransport({ deliberation_result: answer }), 'council')).rejects.toMatchObject({ kind: 'unreadable' })
  }
})
it('reads optional panel size and time box and validates them', async () => {
  expect((await readPanel(fixtureTransport(), 'council'))?.n).toBe(2)
  expect((await readPanel(fixtureTransport({ deliberation_state: fixture('55-deliberation_state_time_box') }), 'council'))?.timeBox).toBe('1h')
  for (const extra of [{ n: '2' }, { n: 0 }, { time_box: 1 }]) {
    const answer = fixture('47-deliberation_state'); Object.assign(answer.deliberation, extra)
    await expect(readPanel(fixtureTransport({ deliberation_state: answer }), 'council')).rejects.toMatchObject({ kind: 'unreadable' })
  }
})
