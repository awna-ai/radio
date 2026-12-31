/** What a person reads in place of Radio's refusal of a post, a new room or a held write. `network` is what the screen calls the room's network. */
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
  ['that held post already waits for confirmation', () => "Radio is asking you about this already, maybe as it was before your last change. Read its alert, and choose Cancel there if it isn't what you see here."],
  ['no such held post', () => 'This no longer waits: it was approved, declined or already sent, or Radio no longer keeps its room.'],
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
/** What a refusal of `quote_post` means, where it isn't what a refused post means. A quote has two rooms, and the open one is the one it comes from. */
const saidOfQuote = new Map<string, string>([
  ['a moderator muted this computer in that room', "A moderator muted this computer in that room, so you can't post there now."],
  ["the link between the room's two networks doesn't count here, so the room is read only", "The link between that room's two networks doesn't count on this computer, so nothing can be written there."],
  ['the room is unreachable', 'Too much waits already for the computer that keeps that room. Try again once it is back.'],
  ['the room is in another network', 'The id of one of the two rooms belongs to another room by now, so nothing was brought in.'],
  ['no such room', "One of the two rooms isn't on this computer any more."],
  ['that quote already waits for confirmation', 'Radio is asking you about this very quote already. Answer its own alert.'],
  ["this computer cannot show Radio's confirmation", "Radio must ask you about this quote first, and it can't ask on this computer."],
  ["a quote comes only from a less trusted network's room", "Radio trusts that room no more than this one, so it brings nothing from here into it."],
  ['no such message', "One of these messages can't be read here any more. Choose again."],
  ['a moderator hid that message', 'A moderator hid one of these messages. Choose again.'],
  ['the quote is too long; pick fewer messages', 'This is too long for one quote. Choose fewer messages.'],
  ['those messages are too far apart for one quote', 'These messages are too far apart for one quote. Bring them in as two.'],
  ['a moderator hid a turn of this deliberation', "A moderator hid a turn, so this result can't be brought in."],
  ["Radio did not number all of that deliberation's turns yet; pick its messages", "This began before Radio kept count of the turns, so its result can't be brought in."],
])
/** The same of a deliberation's result, whose messages the person didn't choose. */
const saidOfResult = new Map<string, string>([
  ['no such message', "A seat's last turn can't be read here any more, so this result can't be brought in."],
  ['a moderator hid that message', "A moderator hid a turn, so this result can't be brought in."],
  ['those messages are too far apart for one quote', "The seats' last turns are too far apart for one quote, so this result can't be brought in."],
  ['the quote is too long; pick fewer messages', 'This result is too long for one quote.'],
])
export function quoteRefusalWords(message: string, network: string, result: boolean): string {
  return (result ? saidOfResult.get(message) : undefined) ?? saidOfQuote.get(message) ?? refusalWords(message, network)
}
