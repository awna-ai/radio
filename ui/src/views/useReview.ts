import { computed, ref, type Ref } from 'vue'
import type { HeldWrite } from '../held'

/** What Radio was asked to do with a held write, with the text the person had then and who they had picked to post it, null for themselves. */
export interface AskedStep { step: 'approve' | 'decline'; text: string; poster: string | null }

/** Which held write the person looks at, and what they did with each, for as long as the view is open. */
export function useReview(held: Ref<HeldWrite[]>) {
  const reviewing = ref<string | null>(null)
  const edits = ref(new Map<string, string>())
  /** Who posts each, by `Review.vue`'s `posterKey`; none, or null, is the person. */
  const posters = ref(new Map<string, string | null>())
  const steps = ref(new Map<string, AskedStep>())
  const review = computed(() => held.value.find(item => item.id === reviewing.value) ?? null)
  /** It stopped waiting while the person looked at it. Radio tells no app why. */
  const settled = computed(() => reviewing.value !== null && review.value === null)
  function asked(id: string, step: AskedStep): void { steps.value.set(id, step) }
  return { reviewing, review, settled, edits, posters, steps, asked }
}
