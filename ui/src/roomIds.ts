export function roomIdFrom(title: string): string {
  return title.normalize('NFKD').replace(/[\u0300-\u036f]/g, '').toLowerCase()
    .replace(/[^a-z0-9]+/g, '-').replace(/^-+|-+$/g, '').slice(0, 64).replace(/-+$/g, '')
}

export function isRoomId(id: string): boolean {
  return /^[A-Za-z0-9._-]{1,64}$/.test(id)
}
