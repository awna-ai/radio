/** Whether the keyboard is in `root` or nowhere, so that moving it takes it from nobody who types elsewhere. Ask before `root` changes. */
export function keyboardFree(root: Element | null | undefined): boolean {
  const at = document.activeElement
  return at === null || at === document.body || root?.contains(at) === true
}
