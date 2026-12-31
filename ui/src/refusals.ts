/** What a person reads in place of Radio's refusal of a post or a new room. `network` is what the screen calls the room's network. */
const said = new Map<string, (network: string) => string>([
  ['a moderator muted this computer in that room', () => "A moderator muted this computer in this room, so you can't post here now."],
  ["that network's rooms are full on this computer", network => `The rooms of ${network} take all the space they may on this computer, so nothing more can be written there.`],
  ['that network was left', network => `This computer left ${network}, so nothing can be written there.`],
  ['this computer was removed from that network', network => `This computer was removed from ${network}, so nothing can be written there.`],
  ["the link between the room's two networks doesn't count here, so the room is read only", () => "The link between this room's two networks doesn't count on this computer, so the room is read only here."],
  ['too many writes into that network; try again later', network => `This computer has written as much in ${network}, or in a network linked with it, as it may for now. Try again later.`],
  ['the room is unreachable', () => 'Too much waits already for the computer that keeps this room. Try again once it is back.'],
  ['that post already waits for confirmation', () => 'Radio is asking you about this very text already. Answer its own alert.'],
  ['that write already waits for confirmation', () => 'Radio is asking you about this room already. Answer its own alert.'],
  ['too many steps wait for confirmation', () => 'Radio has several questions waiting for you already. Answer those first.'],
  ["this computer cannot show Radio's confirmation", network => `Radio can't ask you on this computer, so you can't write in ${network} from here.`],
  ['the room is in another network', () => 'Another room has this id by now, so nothing was sent.'],
  ['no such room', () => "The room isn't on this computer any more."],
  ['no such network', network => `This computer isn't in ${network} any more.`],
  ['the room already exists', () => 'A room of this id exists already, here or in one of your networks. Choose another id.'],
  ['a shared computer holds no rooms of its own', () => 'This is a shared computer, which holds no rooms of its own.'],
])
export function refusalWords(message: string, network: string): string {
  return said.get(message)?.(network) ?? `Radio refused it: ${message}`
}
