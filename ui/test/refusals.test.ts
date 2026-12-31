import { readFileSync } from 'node:fs'
import { join } from 'node:path'
import { expect, it } from 'vitest'
import { quoteRefusalWords, refusalWords } from '../src/refusals'

const said = {
  'a moderator muted this computer in that room': "A moderator muted this computer in this room, so you can't post here now.",
  "that network's rooms are full on this computer": 'The rooms of makers take all the space they may on this computer, so nothing more can be written there.',
  'that network was left': 'This computer left makers, so nothing can be written there.',
  'this computer was removed from that network': 'This computer was removed from makers, so nothing can be written there.',
  "the link between the room's two networks doesn't count here, so the room is read only": "The link between this room's two networks doesn't count on this computer, so the room is read only here.",
  'too many writes into that network; try again later': 'This computer has written as much in makers, or in a network linked with it, as it may for now. Try again later.',
  'the room is unreachable': 'Too much waits already for the computer that keeps this room. Try again once it is back.',
  'that post already waits for confirmation': 'Radio is asking you about this very text already. Answer its own alert.',
  'that write already waits for confirmation': 'Radio is asking you about this room already. Answer its own alert.',
  'that held post already waits for confirmation': "Radio is asking you about this already, maybe as it was before your last change. Read its alert, and choose Cancel there if it isn't what you see here.",
  'no such held post': 'This no longer waits: it was approved, declined or already sent, or Radio no longer keeps its room.',
  'too many steps wait for confirmation': 'Radio has several questions waiting for you already. Answer those first.',
  "this computer cannot show Radio's confirmation": "Radio can't ask you on this computer, so you can't write in makers from here.",
  'the room is in another network': 'Another room has this id by now, so nothing was sent.',
  'no such room': "The room isn't on this computer any more.",
  'no such network': "This computer isn't in makers any more.",
  'the room already exists': 'A room of this id exists already, here or in one of your networks. Choose another id.',
  'a shared computer holds no rooms of its own': 'This is a shared computer, which holds no rooms of its own.',
}
it.each(Object.entries(said))('says “%s” in plain words', (message, words) => { expect(refusalWords(message, 'makers')).toBe(words) })
const saidOfQuote = {
  'a moderator muted this computer in that room': "A moderator muted this computer in that room, so you can't post there now.",
  "the link between the room's two networks doesn't count here, so the room is read only": "The link between that room's two networks doesn't count on this computer, so nothing can be written there.",
  'the room is unreachable': 'Too much waits already for the computer that keeps that room. Try again once it is back.',
  'the room is in another network': 'The id of one of the two rooms belongs to another room by now, so nothing was brought in.',
  'no such room': "One of the two rooms isn't on this computer any more.",
  'that quote already waits for confirmation': 'Radio is asking you about this very quote already. Answer its own alert.',
  "this computer cannot show Radio's confirmation": "Radio must ask you about this quote first, and it can't ask on this computer.",
  "a quote comes only from a less trusted network's room": 'Radio trusts that room no more than this one, so it brings nothing from here into it.',
  'no such message': "One of these messages can't be read here any more. Choose again.",
  'a moderator hid that message': 'A moderator hid one of these messages. Choose again.',
  'those messages are too far apart for one quote': 'These messages are too far apart for one quote. Bring them in as two.',
  'a moderator hid a turn of this deliberation': "A moderator hid a turn, so this result can't be brought in.",
  "Radio did not number all of that deliberation's turns yet; pick its messages": "This began before Radio kept count of the turns, so its result can't be brought in.",
  'the quote is too long; pick fewer messages': 'This is too long for one quote. Choose fewer messages.',
  'that network was left': 'This computer left makers, so nothing can be written there.',
  'too many quotes': 'Radio refused it: too many quotes',
}
it.each(Object.entries(saidOfQuote))('says “%s” of a quote in plain words', (message, words) => { expect(quoteRefusalWords(message, 'makers', false)).toBe(words) })
it.each([
  ['the quote is too long; pick fewer messages', 'This result is too long for one quote.'],
  ['those messages are too far apart for one quote', "The seats' last turns are too far apart for one quote, so this result can't be brought in."],
  ['no such message', "A seat's last turn can't be read here any more, so this result can't be brought in."],
  ['a moderator hid that message', "A moderator hid a turn, so this result can't be brought in."],
])('says “%s” of a result without a word about choosing messages', (message, words) => { expect(quoteRefusalWords(message, 'makers', true)).toBe(words) })
it('knows each refusal by the words Radio has for it', () => {
  const daemon = ['radio/src/server.rs', 'radio/src/server/quotes.rs', 'radio/src/deliberation.rs', 'radio-rooms/src/store.rs', 'radio-rooms/src/outbox.rs']
    .map(file => readFileSync(join(process.cwd(), '../crates', file), 'utf8')).join('\n')
  for (const message of Object.keys(saidOfQuote).filter(text => text !== 'too many quotes')) expect(daemon, message).toContain(message)
})
it('gives any other refusal as Radio said it', () => { expect(refusalWords('not a name', 'makers')).toBe('Radio refused it: not a name') })
it('takes no word every object has for a sentence', () => { expect(refusalWords('constructor', 'makers')).toBe('Radio refused it: constructor') })
