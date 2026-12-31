import { expect, it } from 'vitest'
import { refusalWords } from '../src/refusals'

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
  'too many steps wait for confirmation': 'Radio has several questions waiting for you already. Answer those first.',
  "this computer cannot show Radio's confirmation": "Radio can't ask you on this computer, so you can't write in makers from here.",
  'the room is in another network': 'Another room has this id by now, so nothing was sent.',
  'no such room': "The room isn't on this computer any more.",
  'no such network': "This computer isn't in makers any more.",
  'the room already exists': 'A room of this id exists already, here or in one of your networks. Choose another id.',
  'a shared computer holds no rooms of its own': 'This is a shared computer, which holds no rooms of its own.',
}
it.each(Object.entries(said))('says “%s” in plain words', (message, words) => { expect(refusalWords(message, 'makers')).toBe(words) })
it('gives any other refusal as Radio said it', () => { expect(refusalWords('not a name', 'makers')).toBe('Radio refused it: not a name') })
it('takes no word every object has for a sentence', () => { expect(refusalWords('constructor', 'makers')).toBe('Radio refused it: constructor') })
