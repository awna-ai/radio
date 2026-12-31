import { computed, ref, type Ref } from 'vue'
import type { HeldWrite } from '../held'

/** What Radio was asked to do with a held write, with the text the person had then. */
export interface AskedStep { step: 'approve' | 'decline'; text: string }

/** Which held write the person looks at, and what they did with each, for as long as the view is open. */
export function useReview(held: Ref<HeldWrite[]>) {
  const reviewing = ref<string | null>(null)
  const edits = ref(new Map<string, string>())
  const steps = ref(new Map<string, AskedStep>())
  const review = computed(() => held.value.find(item => item.id === reviewing.value) ?? null)
  /** It was sent or declined while the person looked at it. Radio tells no app which. */
  const settled = computed(() => reviewing.value !== null && review.value === null)
  function asked(id: string, step: AskedStep): void { steps.value.set(id, step) }
  return { reviewing, review, settled, edits, steps, asked }
}
