export function formatWhen(seconds: number, now: number, locale?: string): string {
  const date = new Date(seconds * 1000)
  const today = new Date(now * 1000)
  const day = Date.UTC(date.getFullYear(), date.getMonth(), date.getDate())
  const currentDay = Date.UTC(today.getFullYear(), today.getMonth(), today.getDate())
  const daysAgo = (currentDay - day) / 86400000
  if (daysAgo === 0) return date.toLocaleTimeString(locale, { hour: '2-digit', minute: '2-digit', hourCycle: 'h23' })
  if (daysAgo >= 1 && daysAgo <= 6) return date.toLocaleDateString(locale, { weekday: 'short' })
  return date.toLocaleDateString(locale, { month: 'short', day: 'numeric' })
}
