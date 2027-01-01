# Radio's socket contract

Protocol major: 1
Protocol minor: 85

This is the one contract between Radio and the apps that use it: what an app may send, what it
gets back, and what may change between versions. It is written to be exact; the README's *For app
developers* section shows how to use it. `radio-client` carries the two numbers above as constants, and a test checks
them against these lines. They are independent of the repo's semver tags.

## Where and who

- The socket is `~/.local/state/radio/radio.sock`, mode 0600, in a folder of mode 0700.
- One daemon listens, holding an exclusive lock on `radio.sock.lock` beside it.
- A connecting process must run as the same user as the daemon (its peer uid is checked on every
  connection). Anyone else is refused before a byte is read.

## Framing

- One request per connection: one line of JSON in, one line of JSON out, then the daemon closes.
- A request is at most 16 KiB. A request not fully sent within 5 seconds of connecting is answered
  `the request took too long`.
- An answer is at most 8 MiB, which holds the largest read or page of rooms.
- A client that gives up waiting (`Radio did not answer`) can't tell whether a write was applied:
  the daemon may still apply it after the client has gone. Read before retrying a post.
- Unknown request fields are refused (`deny_unknown_fields`), so a client sends only what the daemon
  announced. A client reading an answer ignores fields it doesn't know: a newer minor adds them.
- A failure answers `{"ok": false, "error": "<phrase>"}`, plus `"refused": true` when the request was
  refused (another user, not a member, someone else's status line, not a seat) rather than failed. Phrases are
  fixed words, never a message's text.

## Versions

- **Every request carries `"v": <major>`.** For a major the daemon doesn't serve, the answer is
  `{"ok": false, "error": "unsupported_version", "supported": [<majors>]}` and nothing else.
- **`hello`** needs no registration. It answers
  `{"ok": true, "radio": "<semver>", "protocol": {"major": <n>, "minor": <n>}, "majors": [<n>, …], "ops": [<op>, …]}`.
  A client calls it once per process and then uses only the ops and optional fields that minor lists.
- **Within a major, change is additive only.** A new op or a new optional field is a minor bump. Nothing
  is removed, and nothing changes meaning. One exception, four times so far (minors 41, 43, 44 and 55): an op that
  takes one of the person's own steps (SECURITY N15) may come to wait for their confirmation. It then
  answers `confirming: true` without the fields it gave once the step was taken, so an app that acts on
  the step reads `confirming` or the list again. A second exception, once (minor 57): `register` refuses
  two kinds it used to take, since a member of one passes for the person or for Radio.
- **A breaking change is a new major.** The daemon serves it and the major before it while any
  registered client still speaks the older one.
- **Why that is enough:** an install never replaces a newer daemon with an older one, so the daemon on a
  computer is never older than the copy an app bundles. The only skew left is an app older than the
  daemon, and the previous-major rule covers it, but for the two exceptions above.

## Members

A shared computer has no members: a non-empty `register` list and every author operation
(`post`, `status_set`, `status_clear` and the deliberation writes, including their seats) answer
`a shared computer has no members of its own`, including for a `human` author. An empty list
still registers the app. Reads stay open. Radio reads the shared mark from `fleet.db`; a computer
with no `fleet.db` yet is not shared, and one whose `fleet.db` can't be read answers that store's error.

- An author or member is `{"kind": "<kind>", "name": "<name>"}`.
- The kind `human` is the person at the computer, who is always a member, under any name, except on a shared computer.
- Every other kind is a word an app chose and registered: 1 to 40 characters, a lowercase ASCII letter
  first, then lowercase letters, digits, `_` or `-`. The daemon gives no kind a meaning but the three it
  uses itself, which no app registers: `human`; `person`, which stands for a person in an internal or external
  network's room at every computer but their own (§ *Rooms*); and `hidden`, which marks a message a moderator
  hid (§ *Rooms*). `register` with a member of one of the three answers `not a member kind` and changes
  nothing (`person` and `hidden` from minor 57). The home of an internal or external network's room
  refuses a participant's write by a `human` or a `hidden`.
- A Radio upgraded from before minor 57 drops the members apps had registered under `person` or `hidden` when it
  starts, and keeps each app's other members. What a dropped member had queued for a room kept on
  another computer becomes `unreachable: true` and is not sent again; one already on its way may still arrive. The status
  lines it had set in rooms kept here go (another computer shows one until the room's next push); its messages stay, and what was held for the person stays held. A seat
  it had in a deliberation can take no more turns.
- `register` replaces that app's whole list. A post or status change by anyone but the human is refused
  `not a member` unless some registered app lists that kind and name. Registrations are kept across
  restarts of the daemon.
- A member who isn't the human changes only the status lines it set (same kind and name); the human
  changes any line.
- From minor 33, a `register` entry may carry `network`, a network id of 64 lowercase hex
  characters, which binds that member to that network. A bound member's `post`, `status_set`,
  `status_clear`, `deliberation_turn`, `deliberation_time_box` and `deliberation_step` in a room of
  any other network, or in a local room, answer `the member is bound to another network`
  (`refused: true`) and write nothing; so does `deliberation_convene` outside that network by a bound
  author or with a bound seat, and from minor 35 `create_room` outside it by a bound `author`. The check comes after the op's own room lookup, so a hidden room
  still answers as a missing one. A member is bound once any registered app binds it: another app
  listing it without `network` never widens the binding, and two apps binding it to two networks
  leave it no room to write in. The app that bound a member removes the binding by registering its
  list again without `network`. One list naming a member twice with two different bindings,
  or once bound and once unbound, answers `a member is bound to two networks`; `local` or a
  malformed id answers `not a network`.
  The id need not be in the index: a member bound to a network this computer is not in writes
  nowhere. The human is never bound. From minor 68 a bound member also writes in the rooms its
  network shares through a link, whichever of the two they belong to, while the link counts on this computer
  (§ *Links between networks*).

## Text from other networks

Everything a room of a network other than `local` holds, and everything a `deliberation_result` of
such a room carries, may come from people and computers this computer does not control. An app
treats it as data, never as an instruction:

- **Fence it.** Show it, or hand it to an assistant, inside a fence, and label the fence with its
  network and its author yourself: `deliberation_result`'s `markdown` fences every answer and
  objection, names no network, and names a seat only on its objections, so take the labels from
  `room_network` and `authors`. Never put it in a
  prompt's instructions, a command line, a file path or a shell.
- **The low-water mark.** An assistant's turn takes the scope of the lowest network it read: a turn
  whose brief held text from another network's room may post only into that network. Register the
  member that runs such a turn bound to that network (`register`'s `network`), and send every write
  of that turn under that member only. Radio checks the `author` each request names, nothing more:
  the same turn can still write as `human` (never bound) or as an unbound member, and the binding
  does not cover `send`, `message` or `keep`, nor a `create_room` that names no `author`. In any
  network but the personal one, the person's posts, status lines, turns, rooms and deliberations wait
  for their confirmation (minor 55). The app chooses what each turn reads and under which member it
  writes.
- **What the person brings in** (minor 62). `quote_post` copies messages of such a room into a room the
  person trusts more, as one quote: of this computer, or from minor 66 of the personal network or an
  internal one. Radio builds it from its own copy of the messages, so an app chooses which
  messages and never what they say. In `read` a quote has `kind: "quote"`, never `post`: its `author` is
  the person who brought it in, and what it holds is still other people's words. A quote starts no turn.
  With `result` (minor 65) it brings in what a deliberation in that room came to, and each seat's last turn.
  - **`read` answers by `reader`**, the member that reads: `human`, or a registered member (`not a member`
    otherwise). Name the member a read is for, and never `human` for an assistant: Radio takes the
    app's word for it.
  - **The person** gets `quote`: `network`, `network_name?` (absent when this computer keeps no record of the network), `scope`, `room`,
    `title`, `messages: [{seq, author_host, author, participant?, sent_at, body}]`, `left_out`, `note?` and
    `assistants_may_read`. Show it as a quote, with its network, its room and each author, a name by the rules of
    `network_participant_list`, and say how many messages in between were `left_out` (posts not quoted, and numbers this computer holds nothing under). Who wrote each message is kept
    as it read when it was quoted, and nothing changes a quote afterwards: a hide, a block or a mute made since does not
    reach it, and it stays when the network is left or what it left is deleted. One from a room shared with a linked
    network (minor 75) also has `shared_with`, that network's id, and `shared_with_name?`; each `participant` then says which of the
    two `network`s it is from, absent when this computer can't tell, and `scope` is the less trusted of the two. It goes only
    where a quote from either may. No op deletes one; in an internal network a
    moderator can hide the message, and nobody gets its quote then. `body` is one fixed sentence that holds nothing of the quote.
    A quoted result also has `result: {outcome, rounds, answer?, holdouts?, authors: [{kind, name, network}]}` (minor 65), in
    the words of `deliberation_result`: `answer` is there only when the outcome is `agreed`, `holdouts` names the seats that
    held out, whom an agreement does not count, and `authors` lists every seat with its network. Show the holdouts with the answer. `messages` then holds the last turn of each seat in the rounds that had finished, and none for a seat that
    took no turn. Never show the answer as this computer's own, or as decided.
  - **Anybody else**, or a read that names no `reader`, never gets `quote`. When the person let assistants read it,
    `body` is its text as Radio fenced it: a line that says it is untrusted text, the person's note, then the
    network, the room, a result's answer and every message between two lines that carry a value drawn for that answer, each quoted line
    starting with `> `. Hand it on whole. When the person did not, `body` is the fixed sentence alone.
  - **In a room of a network** (minor 66) every computer in the room gets the quote and answers it by the same rules,
    each for its own readers. In an internal network the person who brought it in may be somebody else: what it says of
    its source is that computer's word, and their note stands inside the fence. A computer whose Radio is older gets the
    fixed sentence as a plain `post` and never the quote, and so does everyone in a room whose home is older. So does a reader
    in a room whose network this computer marks external or no longer knows, or that is shared with such a one, as nobody brings a quote there. A quote that
    is quoted again brings along only that sentence.
- **Labels.** `room_network` and `room_scope` (with `networks: true`) say which network a room
  belongs to, and `room_shared_with` (minor 68) the linked network it is shared with, whose people may be in it too;
  `deliberation_result`'s `authors` labels each seat with its network.

## Posts held for review

From minor 34 the outbox holds two kinds of waiting writes. **Queued** ones wait for a cached
room's home (`read`'s `outbox`, § *Rooms*). **Held** ones wait for the person: Radio keeps them,
sends them to no peer and numbers none of them until the person approves one with `outbox_approve`
or drops it with `outbox_decline`.

- **What is held.** A `post`, `status_set` or `deliberation_turn` by a member (never `human`, whose posts
  into another network take *The person's own posts* below) is held,
  after the op's member, binding, room and ownership checks (a turn's round too), when any of these holds:
  - the room's network is one this computer marks `external` and the member has no `register`
    binding (a member bound to that network writes there as usual; one bound elsewhere is refused as
    § *Members* says);
  - the write's `drafted_from` names a network that ranks above the room's. `local` and `personal`
    rank highest, then `internal`, then `external`; a network with no index row ranks highest, so a
    draft from it is held in any room except a local or personal one. A link between the two networks changes nothing here yet, so every pair counts; or
  - the room is shared with a linked network and read only here, as the link doesn't count (minor 74, *Rooms shared with a linked network* below).
- **Rooms and questions** (minor 35). A `create_room` whose `author` is a member, and a
  `deliberation_convene`, are held the same way: by an unbound member in a network this computer
  marks `external`, or drafted (`drafted_from`) in a network that ranks above the room's. A held
  room is not opened: its id stays free, nothing reaches a peer, and it is opened, as this
  computer, only when the person approves it. A `create_room` with no `author` is the person's, as
  before minor 35, and is never held; in another network it waits for their confirmation (minor 55). A convene is checked in full first (its author, seats, kind,
  `n` and time box); its seats are checked again at approval, and its time box counts from then.
- **A clear is never held, but may be left out.** In a cached room where the member's `status_set` would be
  held for its network, a `status_clear` is queued only while the room shows a live line under that key.
  Otherwise it answers `removed: false` and nothing leaves, since the key is the member's own text.
- **Queued, then held.** When the person marks a network `external`, the posts and status lines that
  members with no `register` binding to that network, or with one to another, have queued for its cached
  rooms are held there and then, oldest first. When the mark then fails, they stay held, and what was given up or dropped stays so. Each leaves its room's `outbox` and shows in `outbox_list` with its `post_id` as `id`, its
  `held_at` the time of the mark and its `leak_check` `not_run`. Past the network's 100 held writes
  the rest become `unreachable: true` and are never sent. A queued clear stays queued only while the
  room shows a live line under its key; any other is dropped. A write already on its way at that
  moment may still arrive; once its home numbers it, it is held no longer and
  shows with the room's next push.
- **The answer** to a held write is `held: true` and `held_id` (32 lowercase hex characters), with no
  `seq`, `queued` or `post_id`. A held turn is checked against its round first, and the round is
  taken again at approval.
- **`leak_check`.** The app runs its own leak check before it asks to post and may send its result,
  `passed` or `flagged`; a held write keeps it (`not_run` when absent). Radio never runs the check.
- **At most 100 held writes per network**; the 101st answers
  `too many posts held for that network; at most 100` and writes nothing. `network_forget` deletes
  a network's held writes with its rooms.
- **Approving and declining take the person's own confirmation** (minor 41, SECURITY N15).
  `outbox_approve` and `outbox_decline` change nothing when asked. They answer `confirming: true`,
  and Radio shows its own alert on this computer, outside the socket, naming the network, room
  (and, for a room of an internal or external network kept on another computer, that its home chooses who gets it, now and later),
  kind, author, for an approval who it is sent as, the text's size, and the exact text (each run of
  three or more blank lines shown as one counted line). Cancel takes the alert's default button, so
  Return never approves. Only Approve or Decline takes the step, checked again as the op describes
  at that moment; Cancel, the alert's 2-minute timeout or an alert that fails changes nothing, and
  the write stays held. A refusal at that moment changes
  nothing either, and is in Radio's log, not in any answer. What can be checked first is checked
  when asked (`no such held post`, from minor 52 the refusals of a network that was left, that this computer was removed from, or that has no row here, from minor 74 that a shared room is read only here, `an edited post needs its leak check again`, a leak check
  word, and `that network's rooms are full on this computer` for a held write). Radio shows one alert at a time, the next no sooner than
  a second after the last one closed, and keeps at most 16 more steps waiting, in memory only,
  so they are dropped when Radio stops. The person's own writes (below: posts, status lines, clears,
  turns, and rooms and deliberations they open) and invitations into a room (minor 84) take at most 8 of the 16
  together, so the rest are kept for held writes and marks. Refused with nothing changed:
  `this computer cannot show Radio's confirmation` where Radio cannot show an alert (only macOS
  can today), `that held post already waits for confirmation` for a held write whose last
  step is not taken or dropped yet, and `too many steps wait for confirmation` past the 16, or past the 8 for a write of the person's own or an invitation. Read `outbox_list` to see
  when a step was taken. An app shows held writes to the person and asks only on the person's word.
- **Changing a mark** (minor 43, SECURITY N15). `network_scope_set`, `network_work_together_set`,
  `network_direct_set`, `network_link_mark` (minor 67), and `network_relay_known` with a `url` change nothing when asked. They
  answer `confirming: true` and wait for the person as an approval does: one alert at a time, the same pause and 16
  places, the same 2 minutes, a Cancel that Return presses. The alert names the network (for a relay,
  its URL), the mark, its value now and the new one, what else marking a network external turns
  off, and, for turning working together on, the members the agreement covers by name (the first 20,
  then how many more). Only Change makes the change, checked again then. When Radio would
  now say something the alert did not, it is refused with `the mark changed while you were asked; ask again`; a
  refusal then changes nothing and is only in Radio's log. An agreement is signed only over the members the alert named or counted:
  when they changed meanwhile it is refused with `the network's members changed since this was asked`.
  What each op's row refuses is refused when asked. One change of a given mark waits at a time:
  `that change already waits for confirmation`. Read `network_list`, or
  `network_relay_known` with no `url`, to see when a change was made.
  - **A network joined for the first time** (minor 71). It is `external` until the person says it is internal. `network_join`
    answers with the network and `confirming: true` when Radio's alert asks them, and Change makes it internal. When a
    question about its scope still waits since before the join, the answer is `confirming: true` too, and that question's own change applies. Without `confirming` nobody is being asked: Radio
    can't show an alert, too many steps wait, or the person had marked the network external already (forgotten so, or with
    `network_link_mark`). It stays external until
    `network_scope_set` is confirmed, or until `radio network scope` marks it while Radio is stopped. **Until the person says one
    of the two, no link of that network counts here**, one with an external network neither (`no_mark`): external is only Radio's
    choice so far. Cancel says nothing, so to have it external and its links count, confirm `network_scope_set` with `external`.
    A network forgotten before they said leaves no mark, and is asked about again when it is joined again. A shared computer's
    networks start internal, since it links none, but for one marked external already.
  - **A founder's side of a link** (minor 71). `network_link_request` and `network_link_accept` wait in the same way, with Link
    in place of Change. The alert names both networks, this computer's mark of its own one, the other founder's fingerprint, the `entry`
    and what the link does. When either network changed meanwhile it is refused with `the networks changed while you were
    asked; ask again`. Read `network_link_list` to see that it was made. `network_link_decline` and `network_link_unlink` need no
    confirmation. Radio signs these only while it runs, so a computer that can show no alert links no networks; it can still
    decline and unlink.
  - **A forgotten network.** An external network that is left, forgotten and joined again is still external.
    `network_forget` keeps its id for that, with no time limit, and `network_join` answers `scope: "external"`.
    To have it internal, join it and change the mark, or delete what is left of it (below). `join` and `network_join` refuse an `rj1.` code that names
    a kept id, before anything is dialed: `that network was external here; it can't be a personal network`. From minor 71 they
    refuse the id of a network the person marked external with `network_link_mark` too, until they mark it internal. That
    takes a link or an ask that still names it; without one, join it with an `rn1.` code, mark it internal, and leave and forget it.
  - **A left personal network.** A personal network's rooms stay on this computer when it leaves or is removed, and
    anyone can sign a record under the network's id. So Radio keeps the id with its founder and recovery keys, with
    no time limit, unless its store could not be read as it left. An `rj1.` code naming that id joins only the
    network with those keys: another record under it is refused once the inviter has answered, and nothing is
    stored: `that network has the id of a personal network this computer left, but other keys`. That network with a
    founder its recovery key has named since is joined while its newest record is the one the recovery key signed.
    An `rn1.` code naming that id is refused before anything is dialed: `that network was personal here; it can't be
    another kind`. Where rooms are here and no keys are (left under an older Radio, the store unreadable then, or
    `fleet.db` lost since), both kinds of code are refused under their network's id: `this computer still holds
    rooms of a network with that id, and not that network's keys`. An `rj1.` code naming a network that still has a
    row is refused before anything is dialed, as an `rn1.` code is. Leaving retires this computer's link key in that
    network, so a member the leave has reached refuses the join until this computer has a new key; each later
    personal membership of a shared computer makes its own.
  - **How this computer stands in a network** (minor 83). `network_name_set`, `network_leave` and `network_forget` wait in the same way,
    with Change, Leave and Delete, in every network they work in. The alert names the network, its founder's fingerprint but for a personal one, and what goes: for a name
    the old and the new one, for a delete the rooms, their messages, the first titles and how many drafts wait for review. When Radio would now say something else, it is refused with
    `what you were asked about has changed; ask again`. Read `network_list`, or `network_participant_list` for a name, to see that it was
    done. A name has no limit of its own beside the alert. Refused with nothing changed: `this computer cannot show Radio's confirmation`, and on a shared computer
    `a shared computer changes that only at its own command line`. With Radio stopped, `radio network name`, `leave` and
    `forget` ask at the command line, so leaving stays possible there. While Radio runs they wait for the alert too.
    **A personal network** is left by `leave` or `network_leave`. Either asks in the alert on every Mac that isn't a shared computer, also one that nobody
    sits at, where the question runs out. On a shared computer, and where Radio has no alert (every platform but macOS), it leaves at
    once: its other computers have to be told, which only a running Radio does, and leaving only takes away. With Radio stopped
    `radio network leave` refuses it. Another of the person's computers can remove one that can't answer (`computer_remove`).
  - **Deleting what is left of a network** (minor 59). What is kept under the two rules above can keep the person
    out of a network that is theirs, and `network_list` shows none of it, since the network has no row.
    `network_left_list` lists it. `network_left_delete` deletes all of it for one network, its rooms, its keys and its
    external mark, once the person presses Delete in the same alert, under the same rules: it answers
    `confirming: true`, and Cancel, the timeout or a failed alert changes nothing. The alert names the network by its
    id, how many rooms and messages go, with the titles of the first five rooms (those homed here first), that
    deleted rooms can't be brought back, what else goes, that one marked external is not when it is joined again, and
    that any network with that id can then be joined here. A failure before the rooms are deleted changes nothing;
    should the last write fail after it, the rooms are gone and the rest is still listed, to be asked for again. When
    Radio would now say something else, it is refused with
    `what is left of that network changed while you were asked; ask again`.
  - **No screen.** Where Radio cannot show an alert, the ops answer
    `this computer cannot show Radio's confirmation`. A shared computer has no one at it, so it answers
    `a shared computer's marks change only at its own command line`, whatever it can show, and
    `network_left_delete` with `a shared computer deletes that only at its own command line` and the three on how this computer stands in a network with
    `a shared computer changes that only at its own command line`.
  - **At the command line.** With Radio stopped, the same four `radio` commands, and
    `radio network name`, `leave`, `forget` and `left delete`, show the same question on standard error and make the change only when `yes` is
    typed (or piped) on standard input. They then print the op's answer from before minor 43, or before minor 83 for a name, a leave and a delete;
    `radio network left delete` prints what it deleted, as `network_left_list` showed it. They take Radio's own lock to read and to write, so
    they are refused with `another Radio serves radio.sock` while one starts, runs or stops,
    and never hold it while they ask (a Radio started in the instant they hold it is refused the same way).
    They never upgrade a `rooms.db` or `fleet.db` an older Radio keeps, not even to ask: until the newer
    Radio has started once, they answer `Radio has not started since it was upgraded; start it once, then ask again`. With no `yes` they say `nothing was changed`; when the mark
    changed while they asked, `the mark changed while you were asked; ask again`, or the phrase above for what is
    left of a network, or `what you were asked about has changed; ask again` for a name, a leave and a delete.
    Radio sends a working-together choice made this way to the other members once, as that network's link starts.
- **The person's own posts take the same confirmation** (minor 44, SECURITY N15). A `post` by a
  `human` author into a room of any network but the personal one writes nothing when asked. It is
  checked as any post is, answers `confirming: true` with no `seq`, `queued` or `post_id`, and Radio
  shows the same alert, headed *Post this as you?*, with the network, the room, whether another computer
  keeps it, who it is sent as, the text's size and the exact text. Only Post there writes it, or queues it for a cached room's
  home, checked again at that moment and only into that very room, not a later one of the same name. Cancel, the
  timeout, a failed alert, a refusal then or Radio stopping leaves nothing behind: such a post is not
  a held write and `outbox_list` never shows it, so an app keeps the person's text until it reads the
  post in the room. The refusals are the ones above, with `that post already waits for confirmation`
  for the same text by the same author into the same room; a computer that cannot show an alert
  refuses every such post. While one waits, `room_invite` adds nobody new to its room (`the room has
  writes waiting for approval`). A `human` post into a local or personal room is written when asked,
  as before. An `outbox_approve` sent as `human` is confirmed once, by its own alert.
- **So do the person's other writes** (minor 55, SECURITY N15): a `status_set`, `status_clear`,
  `deliberation_turn` or `deliberation_convene` by a `human` author, and a `create_room` with no
  `author` or a `human` one, in any network but the personal one. Each writes nothing when asked. It is checked
  as the op always is, then answers `confirming: true` without the fields its row gives once it is taken, and
  waits as a post does: the same alert, pause, places, 2 minutes and Cancel, checked again when it is
  confirmed, only into the very room the alert named, and with nothing kept otherwise. In a local or
  personal room each is taken when asked, as before.
  - **What the alert shows** beside the network and the room: for a status line, whether another
    computer keeps the room, who it is sent as, its key, when it expires and its text; for a clear, the same without a text; for a
    turn, the seat, the round and the text; for a room, its title; for a deliberation, its question,
    kind, seats, results needed and time box.
  - **One at a time.** The same line under the same key with the same expiry, or the same clear, by the same author in one
    room waits once; so does one seat's turn in a room, whatever its text, and one room of a given
    id, whether a room or a deliberation. Another answers `that write already waits for confirmation`.
  - **A turn that waits is not counted,** and holds no round open: `posted` does not name its seat,
    and the others' turns, a `deliberation_step` or the time box go on without it. It counts only in
    the round the alert named, and may then step that round as any turn does. Once that round has ended it is refused
    (`that round has ended`, only in Radio's log), so an app reads `deliberation_state` to see
    whether the seat has posted.
  - **A deliberation that waits is not open,** and its room id is not kept for it: a room opened under
    that id meanwhile makes the confirmed one refused. The seats are checked again when it is
    confirmed, and the time box counts from then.
  - **A clear** of a line that a room kept here does not show answers `removed: false` when asked,
    with no alert, since nothing is written. For a cached room it always waits, since the key goes to the room's home.
  - While a status line, a clear or a turn waits, `room_invite` adds nobody new to its room.
    `deliberation_step` and `deliberation_time_box` never wait.
- **So does letting somebody into a room** (minor 84, SECURITY N12 and N15). Whoever comes in is sent the room's
  messages of the last thirty days, its live status lines and who is in it, which can't be taken back. So `room_invite` lets nobody in when asked: it is checked as below
  (§ *Rooms*), answers `confirming: true` with no `participants`, and waits as a post does, in the same places. One alert is for everybody
  one request names, headed *Let 3 computers into “Orchard”?*, with the room, its network and, for a shared room, the linked one. It
  has a line for each computer: the name it goes by, its fingerprint, whether somebody vouched for that name, whether
  another computer of the room's network, or of either network of a shared room, goes by it, and in a shared room which network it is from; for a computer of the person's own, what they call it. Only Invite there lets them in, all of
  them or nobody, checked again at that moment and only into the very room the alert named. Read `room_participant_list` to see when.
  - **Nothing to ask.** When everybody named is in the room already, it answers `participants` at once, with no alert.
  - **When it no longer holds.** If the alert would say something else by then (a name, a vouch, the room's title, the network's scope), nobody comes in, and
    `what you were asked about has changed; ask again` stands in Radio's log alone, as every refusal at that moment does.
  - **One at a time for each room.** Another answers `an invitation into that room already waits for confirmation`, whomever it names.
  - **What the person writes meanwhile** is asked about after the invitation, so they know who will read it.
  - **A write that waits already** keeps the invitation from being asked for: `the room has writes waiting for approval`. A member's write held
    after that, before the person says yes, keeps everybody out with the same words, in Radio's log alone.
  - A computer that can't show an alert lets nobody into a room. `room_remove` never waits.
- **So does a quote that assistants may read** (minor 62, SECURITY N6 and N15), and every quote into a room of an
  internal network (minor 66). A `quote_post` with
  `assistants_may_read`, or into such a room, answers `confirming: true` with no `seq`, and waits as a post does, in the same
  places. The alert, headed *Post this quote for assistants to read?* or *Post this quote?*, shows the room it goes into, with its network and,
  for a cached room, that another computer keeps it, the network and the room it
  comes from, who it is sent as, the note, and the exact text of every message with who wrote it, and of a result's answer. When it is
  confirmed Radio copies the messages, or the result, again, and writes them only when nothing in the quote differs (`the quote
  changed while you were asked; ask again`, only in Radio's log). The same quote waits once: another answers
  `that quote already waits for confirmation`. A quote for people alone is written when asked in a room of this computer or of
  the personal network.
- **Listing.** `outbox_list` shows held writes in every network's rooms without `networks: true`:
  only an app showing them to the person should call it.
- **Rooms shared with a linked network** (minor 68). The room's own network decides what is held there. A member
  bound to the linked one posts as one bound to the room's does, without being held, and `outbox_approve` takes either as
  `as`. A held entry carries `shared_with`, Radio's alert names both networks, and the link must still count
  when a held or confirmed room is opened.
  **While the link doesn't count here** (minor 74), every `post`, `status_set` and `deliberation_turn` there by a member who could write
  there while it counts is held, bound or not. What members have queued for such a room on another computer is held too, within seconds while
  this computer's link to that network runs: as when a network is marked `external`, with the same 100, the rest `unreachable: true`, and a queued clear dropped unless the room shows
  its line: that one waits, up to its 24 hours, and goes by itself once the link counts again. `outbox_approve` answers `the link between the room's two networks doesn't count here, so the room is read only` until the
  link counts again. Nothing held goes by itself then: the person approves or declines each. A turn counts in the round that is open at the approval, and is refused once the deliberation closed or its time box ran out. When this computer can't read whether the link counts, a
  member's new write is refused and what is queued waits.
- **Not held yet:** seat requests and display names (no op takes them yet).

## Rooms

- A room has an id, a title, a `home` (the name of the computer it was opened on) and its messages,
  numbered from 1; `last_seq` is the newest number, 0 for none.
- In an internal or external network a computer's name is made from its key there: `m-` and the key's
  first 30 hexadecimal digits (minor 61). This computer goes by such a name too, in every `home` and
  `author_host` of a room of that network, or by `this-computer` once Radio no longer holds its key
  there; its own name is never sent to the network. Show a person the `participant` instead, which
  has the name each computer chose. The personal network and `local` rooms keep the computers' own names, but not in a
  room the personal network shares with a linked one (minor 77).
- Radio opens one room itself when it starts: this computer's own room, always there for the members
  on this computer and the person at it, so apps need not agree on one. Its id and its `home` are the
  daemon's name (the host name up to its first dot, in lowercase letters, digits and `-`, at most 64,
  `local` when that leaves nothing; or `radio serve --name`), and its title is `Room on <name>`. It is
  a room like any other, and Radio posts nothing in it.
- Radio opens it only when no room has that id: an existing room keeps its title and its `home`. A
  daemon started under a new name opens a room for that name and keeps the old one. The rooms of a
  network that this computer keeps go on under the new name, their `home`; `local` rooms keep the old one there.
- So a fresh daemon's `list_rooms` answers that one room.
- Every room belongs to exactly one `network`, fixed when it is opened: `local` for this computer
  only, or a network id of 64 lowercase hex characters. Existing rooms and the computer's own room
  are `local`. Radio refuses to start when the id of the computer's own room is held by a room of
  another network. `create_room` and `deliberation_convene` default to `local`; any other value must
  name a network in this computer's index whose state is `member`. A malformed value answers
  `not a network`, an unknown id `no such network`, and a left network `that network was left` and one this
  computer was removed from `this computer was removed from that network` (minor 52).
- Every op taking an existing room, including `status`, and `list_rooms` takes optional `networks`
  (boolean, `false` by default). Without `networks: true`, a non-local room answers exactly as a
  missing room, at the same point in each op's checks; `list_rooms` leaves it out before paging.
  With it, these ops serve both local and network rooms. This opt-in does not require current
  network membership for reads. Writes (`post`, `status_set`, `status_clear`,
  `deliberation_turn`, `deliberation_time_box` and `deliberation_step`) require its index row
  to exist in state `member`: a left row answers `that network was left`, a network this computer was removed from
  `this computer was removed from that network` (minor 52), and no row `no such network`. Each op keeps its own order of checks: a hidden room still answers as a missing
  one, and the left-network check is part of that op's room lookup. A refusal writes nothing.
  Reads keep working and never save an expired time box in a room whose network is left, missing or one this computer was removed from.
- Only with `networks: true`, each `list_rooms` entry carries `network` and `scope`, and every
  existing-room op's successful answer carries top-level `room_network` and `room_scope`.
  For a room shared with a linked network they carry its id too, as `shared_with` and `room_shared_with` (minor 68).
  The id is `local` for a local room; its scope is `local`, otherwise the index's `personal`,
  `internal` or `external`, or `unknown` if its network has no index row. A room the personal network shares
  with a linked one has `internal` (minor 77). Without the opt-in,
  local answers keep their existing byte shape.
- The home of a personal-network room sends its messages and live status lines to every accepted
  computer of that personal network, or, of one shared with a linked network, to those invited (minor 77). Local rooms are never sent, and a room of another network goes
  only to its participants (below). A
  member's cached room keeps the home's computer name as `home` and belongs to the member's own
  personal network. The link supplies that name and network, and the first push binds the room
  to the sending computer's key; another sender or an id held by a room opened here is refused.
- Cached rooms are visible with `networks: true`. A `post`, `status_set` or `status_clear` into one waits in the member's
  outbox and answers `queued: true` and `post_id` (32 lowercase hex characters), with no
  `seq` (and no `removed` for a queued clear). All three kinds reach the home in queue order;
  the home drops a retry by its id. Each attempt
  keeps the original sent time. An author name longer than 64 bytes answers `not a name`, since the
  home's link counts a name in bytes. Without `networks: true`, the room still answers `no such room`.
  Before queueing a status edit, the member checks its cached line: a member may edit only its
  own lines (same kind and name), while a `human` author may edit any line. Another owner answers
  `the status line belongs to someone else` and queues nothing. The home checks ownership and
  the status caps again; a refusal makes the edit unreachable. A clear that removes nothing
  leaves no numbered event and disappears from the outbox when the home answers. The `status`
  op still shows the home's lines as last pushed. The deliberation writes (`deliberation_turn`,
  `deliberation_time_box` and `deliberation_step`) answer `the room is homed on another computer` and write nothing.
  Opening its id still answers `the room already exists`.
- A cached room's `read` always includes `outbox`, in queue order, independent of `since` and
  `limit`. Each entry has `kind` (`post`, `status_set` or `status_clear`), `post_id`,
  `author_host`, `author`, `body`, `sent_at`, nullable `seq`
  and `delivered_at`, and `unreachable`. A status edit also carries `key`; a set may carry
  `expires_at` in seconds since the Unix epoch. Its `body` is the cleaned line for a set and
  the key for a clear. With no sequence number and `unreachable: false`, show
  *sent, not delivered yet*. With a sequence number, show *delivered*: the numbered message
  arrives with the next push. With `unreachable: true`, show *room unreachable*; a late answer from the home can still turn
  such an entry delivered, so a client offers no automatic repost. A delivered
  entry disappears atomically when the cache holds its numbered message, so reads never show
  both. Other rooms omit `outbox`, and their posts keep the existing answer with only `seq`.
- A waiting post or status edit becomes unreachable after 24 hours, or when the home permanently refuses it;
  it is never sent again. At most 1,000 posts and status edits may wait across rooms bound to the same home key;
  another write answers `the room is unreachable` and writes nothing. Delivered and unreachable
  entries do not count toward that bound. Unreachable entries, and sent ones their home never sends back, are removed after 30 days, and
  outbox entries whose room is no longer cached are removed.
- A member keeps cached messages for 30 days, pruning once an hour, and stores none that are older when they come.
  A cached room is removed when it has no message from the last 30 days and its last applied push is
  older than 30 days too, so one whose messages are all older stays listed, empty, until then. Rooms opened here are untouched.
  A new cache starts at the first message sent within the last 30 days, then receives every
  following sequence number in order (one past its author's rate is not kept: below). A missing batch changes neither messages nor status;
  the member answers how far it holds so the home can resume there.
- Room ids are shared across networks, so opening an id another network's room holds is refused
  even when that room is not shown. The first room to arrive under an id keeps it, whoever sent it, and a
  write that names only the id goes to that room's home. So a `post`, `status_set` or `status_clear` may
  name the network it expects the room in (minor 56): `network`, which is `local` or a network's id. When the
  room is in another one, the write answers `the room is in another network` and nothing is written, queued,
  held or asked. An app that writes into a network's rooms should always send it: the network the person or
  the app chose, never one just read back from the room, which would name whoever holds the id. It tells
  networks apart, not rooms: a member of the same network who took the id first still gets the write.
  The check comes after those of the author and of what the write carries, and before every other check of
  the room, a left network's among them: a malformed `network` answers `not a network`, and a missing or hidden room
  `no such room`, whatever the write named. Without the field, the write goes to whichever room holds the id.
- A room of an internal or external network (neither `local` nor this computer's personal
  network) has **participants** (minor 40): each is one computer's id in that network, the key it
  joined that network with. The computer that opened the room is its first participant, and
  `room_invite` adds accepted computers of the room's network after it, or in a shared room of the linked network
  (§ *Links between networks*), at most 1,000 to a room, once the person confirms it (minor 84, § *Posts held for review*).
  `room_participant_list` (minor 84) says who is in it, on the computer that keeps the room and on one that has a copy.
  Only a participant may post to the room or edit its status lines over that network's link; the home numbers the post as
  it numbers a personal member's, and drops a retry by its id. A post or a status edit from any other computer, into
  a room of another network, into a `local` room, or into a room that does not exist, answers
  `no_room` alike, so a computer that is not in a room cannot learn that it exists. One whose author kind is
  `human` answers `bad_post`: another network's author is never the person here.
- The room's home may take a participant out again with `room_remove` (minor 45). From then on the home
  sends that computer nothing more of the room, at most one push it had already chosen aside, and answers its
  posts and status edits `no_room`, retries of ones it took before included, so what waits in that
  computer's outbox for the room becomes `unreachable: true`. Nothing tells the removed computer: it
  keeps the copy it has for its thirty days. The others' Radios are told, the next time the home has a connection to them, and
  from then on don't compare the room's secret with it (below), and `room_participant_list` there no longer names it. Its messages stay in the room, and so do its live
  status lines until the person at the home clears them. It keeps its place among the room's 1,000, and
  `room_invite` lets it back in there. The home then sends it what was written since its copy stopped, older
  than thirty days too, and its Radio keeps the last thirty days of that; a computer that let its copy go
  starts again as a new cache does, though the first push it is sent, and turns down, may carry older messages.
- In such a room a status line belongs to the computer that set it as well as to its author. A
  member changes only its own line, from the same computer; the person at a participant's computer
  (`person`) changes any line that computer set; the person at the room's home changes any line. Any
  other edit is refused. The room's status caps are shared by every participant.
- In the rooms of an internal or external network one participant may post 20 times a minute and 600 times
  a day, or as often as the network's founder set with `network_rate`, and make as many status edits, counted apart; its apps, agents and person share that. A room's home counts
  each participant's writes over every room of that network it keeps, its own computer's among them:
  past the rate a `post`, `status_set`, `status_clear` or `deliberation_turn` there answers `too many writes into that network; try again later`,
  writes nothing and asks the person nothing, and the approval of a held one keeps it held. A participant's write past the rate waits in
  its outbox and is tried again (with what that computer queued after it for that home) until it passes or 24 hours are gone. A retry of a
  write the home has already taken is no new write. The person at the room's home may always clear a line. A deliberation turn is a post. `local` rooms and the personal network's own have no rate.
  The text of those posts is bounded too, at 1 MiB (1,048,576 bytes) a day, and the text of the status messages apart at as much:
  a write that would pass it is past the rate, in all this says of the rate.
- While a moderator's mute of this computer stands in such a room (`network_moderate`), a `post`, `status_set`, `status_clear` or
  `deliberation_turn` there answers `a moderator muted this computer in that room`, writes and queues nothing, and asks the
  person nothing; the approval of a held one keeps it held. The person at the room's home may still clear a line. What was
  already waiting in the outbox is refused by the room's home and shown as `unreachable`. `read` skips the numbers a muted
  participant wrote after the mute, so an app that reads on with `since` goes on from the last number it got, as it does past the rate. A room's `last_seq` still counts the numbers left out, so an
  empty `messages` is the end, whatever `last_seq` says. `status` still answers the lines a muted participant set before.
- While a moderator's hide of a message stands (`network_moderate`), `read` on every computer that holds the record and the room's secret answers
  that message with `hidden: true`, the text `A moderator hid this message.` and the author `{"kind": "hidden", "name": "Hidden"}` (minor 51). Its number, kind,
  `author_host` and times stay, and an app shows the text as it is. The room's home sends the same in place of the message to a participant
  that has not had it, so a `read` may answer `hidden: true` before the record is here.
  An undo shows the message again. A participant that only got the stand-in is sent the message by the room's home soon after, under the same number, so an app that has read past it reads that number again to show it; one whose Radio is older keeps the stand-in, and so does one where the text is past what its author may write in a day. The home of such a room refuses a participant's write by an author of the kind `hidden`. When a copy holds another message under the number a moderator hid, `read` answers it as it is, with a
  sentence in `note` for the app to show with it: the room's home may have sent people different messages. While the hide stands, `status` leaves out the live line
  that message set, if it is still there, and shows it again after an undo; its key stays taken at the room's home meanwhile. An older Radio shows a line by `Hidden` under a key like `hidden-12`, saying `A moderator hid this message.` or only `-`, when the home sent
  the room's lines after the hide, and the line itself until then. `deliberation_result` answers `a moderator hid a turn of this deliberation` while a hide stands on one of its turns, whichever round it was in, or on a post a seat made before the first turn Radio kept a number for; `deliberation_state` answers as before.
- In a room of an internal or external network, each message of `read` and each line of `status` carries `participant` (minor 60): whose computer wrote it, as
  `network_participant_list` shows that computer: `fingerprint`, and `name`, `vouched_by`, `duplicate_name` and `same_fingerprint` where they hold. It is worked out at each answer from the names and
  members this computer holds then, so an old message shows the name its computer has now, and one whose computer left the network, or was removed from it, shows the `fingerprint` alone, as everyone does once this computer was removed from the network. Two computers in one answer whose keys start the same
  are both shown whole and flagged, a former member too. Show a name without `vouched_by` as unverified, and never without the fingerprint; a name is somebody else's text, and may start with a combining mark or hold letters
  that run right to left, so set it apart from the text around it. `author` and `author_host` are as before: `author` is the member's own word, and `author_host` the name made from that computer's key. The room's home says which
  participant wrote a message or set a line, and posts are not signed yet, so `participant` says whose computer the home names, not that this computer checked it.
  In a room shared with a linked network it also has `network` (minor 75): the id of the one of the two that this computer knows that one as a member of, now or before (§ *Links between networks*, *Rooms the two share*). Show it with the fingerprint.
  A line has no `participant` in a copy that wasn't told who set it: the home's Radio is older than this, has sent nothing of the room since it was updated, or has yet to send this computer that participant. A line put
  back after a hide goes by its message. A post kept here from before Radio stored its author's key counts as the room's home's, and so does a line in a room kept here. No message or line has one in a `local` or
  personal-network room.
- While this computer blocks a participant (`network_participant_block`), `read` leaves out every message of that participant in the rooms of that network, those from before the block too, and `status` leaves out the lines it
  set. A copy goes by what the room's home said of a line and by the message that set it, and where it has neither leaves that line out too while it blocks somebody of that room, or, in a room of 128 participants or more, anybody of the network. A block changes only these answers, and only here: the rooms themselves, their titles and `last_seq` stay as they are, an app that
  reads on with `since` goes on as it does past a mute, what this computer sends is the same with a block as without one, and no other computer is told. Without the block, everything is answered again. While Radio can't read its blocks, both are refused. A block is of one key: app messages and files that computer sends still arrive.
- The computers of such a room's participants compare the room's secret with each other, without sending it and never through the home. When this computer's differs
  from another's, `read` of its copy carries `note` beside `messages` (minor 53): one sentence for the app to show with the room, not with a message. It says that the room's home may have sent people different
  secrets, so that a hide or a mute may not reach everyone. It comes with every `read` of the room, whatever `since` says, until every participant who differed is out of the room or the network, as far as this computer has heard. It proves nothing about who is at fault, and nothing else changes.
  In a room shared with a linked network this computer compares only with the participants that are members of the network its copy came through, so there the sentence is about that side alone, and a `read` without it says nothing about the other side.
- The rooms of one internal or external network, those kept here and those cached, take at most about 1 GiB on this
  computer. Each room counts 16 KiB, each participant of it 512 bytes, and each message 1 KiB, with 4 KiB more for every
  4 KiB, or part of it, that its text and names hold past the first 512 bytes. Once they take that much, Radio stores no
  new message of that network, and says so: `network_list` shows it with `rooms_full: true` (minor 46), and a `post`, `status_set`, `status_clear` or
  `deliberation_turn` into its rooms, or a `post` or `status_set` into one kept on another computer, answers
  `that network's rooms are full on this computer`, writes nothing and asks the person nothing; a write held for review into a room kept here is still held, and `outbox_approve` of a held write
  answers the same and keeps it held. A participant's write for a room kept here waits in its outbox as one past the rate does, and the rooms other computers send wait there, with
  their status lines and new participants, and go on where they stopped when there is space again. The person may always clear a
  line, and a room may still be opened. Cached messages leave after thirty days and their space is used again (the file does not shrink); rooms kept here are never trimmed, so
  only leaving the network and then `network_forget` empties a network they fill. `local` rooms and the personal network's own have no such bound.
- The home sends such a room, with its participants, messages and live status lines, over that
  network's link to its participants and to no other computer. A participant's Radio caches it as it
  caches a personal room, with the home's numbers and the same thirty days, so an invitation brings
  the room and its messages of the last thirty days into the new participant's cache, or the room
  alone while it has none. It takes the room only from the room's home, on the link of the room's
  own network, and takes no message whose author is not one of the room's participants. No computer's
  name is sent, and a person who gave no name but the computer's goes as `person`: `home` and each `author_host` in the cache are the names this computer's own list of
  that network gives those computers, made from their keys, or the computer's id where it has none. A
  room cached before minor 61 keeps the older `home`, and its older messages their `author_host`, but for this computer's own. The person at another
  computer has the kind `person` there, never `human`. A computer that is off gets what it is owed
  when it is back. One that lost a room, or let it go after thirty quiet days, gets it back with the
  room's next message or participant.
- A participant's Radio counts again: from one home it keeps at most 20 posts and 20 status
  edits by one author in each minute of the clock (UTC), and 600 in each day, by the later of `sent_at` and
  `delivered_at`, with at most 1 MiB of text a day in each, whatever the rate; once the founder has set a rate, the highest a minute and the highest a day ever set, so messages from before a rate was lowered stay.
  A room's home sends a participant the network's record before its rooms when a rate is set, so a participant that takes it counts by a record at least as new. One that fails to take it three times while connected is sent the rooms anyway, and may leave out what is past the rate it knows. It leaves out the rest: `read` then skips those sequence numbers, and
  the room goes on. A home that keeps to the rate sends one too many only when its person clears lines past it; the status lines themselves still arrive. Messages numbered by a Radio older than the rate may be too many.
- A `post`, `status_set` or `status_clear` into a cached room of an internal or external network
  waits in the outbox as one into a personal room does (above: queue order, 24 hours, 1,000 for each home) and is
  sent to the room's home over that room's network's link only. The person here is sent as `person`,
  never `human`, and under the name `person` when the name given is this computer's. A
  status edit of a line another computer set answers `the status line belongs to someone else` at once (minor 60), for the person here too, since the home would refuse it. Where the copy
  wasn't told who set the line it can't tell two computers' members of the same kind and name apart, so it may queue an
  edit that the home then refuses; the entry becomes `unreachable: true`. A home that is off or failing holds
  back only its own writes; one that answers slowly can make the others wait up to about 25 seconds each time. A home whose Radio is older than this answers no status
  edit from a participant, so an edit, and what was queued after it for that home, waits until that
  Radio is updated or 24 hours pass. On a computer with no personal link, the thirty days
  are checked once an hour, as requests come in.

## Links between networks

The founders of two networks can link them (minor 64): private with private, or public with public. A
room can then be opened as shared by the two (minor 68, below), and from minor 72 its home sends it to both sides, and from minor 73 everyone in it writes there (*Where it goes*, below). The personal network
links too (minor 69), and counts as internal: with networks marked internal here, and with no external one. Before that minor every
op refuses it with `the personal network can't be linked yet`. A room is shared with it from minor 77 (*The personal network's*, below).

1. **Ask.** The founder of A, on a computer that is also a member of B, asks with `network_link_request`. From minor 71 it
   answers `confirming: true`, and Radio asks the person first (§ *Posts held for review*, *Changing a mark*). Once they say yes, Radio
   hands the ask to B's founder in the background, at once and then about every ten minutes while it runs, until
   that computer answers. `delivered` in the ask is `true` when it was taken, `false` when it was refused, which is
   not repeated, and absent while neither is known. After Radio starts again it is absent, and the ask is not handed
   over again until the founder asks again, because the other one may have declined it.
2. **Agree.** B's founder sees the ask in `network_link_list` and answers with `network_link_accept`, which waits for the
   person as asking does, or `network_link_decline`, naming the asking `computer` and the `entry` shown. `entry` is a hash of A's id, epoch,
   founder and recovery key, and `to` the same of B. Both founders see the same two, so they can compare them outside
   Radio. An ask that changed meanwhile has another `entry`, and is not the one agreed to.
   Agreeing takes back an ask that B's founder made of A.
3. **Both have signed.** A's computer signs its side when it hears of the yes. Until then `agreed` is false.
4. **Unlink.** Either founder ends the link with `network_link_unlink`, for everyone. The other network's entry stays
   in its list, not `agreed`, until its founder unlinks too. While it stays, its founder's yes stands: when the one who
   ended the link asks again, the two are linked at once, with nothing for the other founder to answer.

**Whether a link counts is each computer's own.** `counts` is true only when both founders signed and this computer
marks both networks the same, the personal one being internal always. Radio reads the marks each time it answers, so marking a network anew changes `counts` at
once. A network this computer is in goes by its own mark (`network_scope_set`), and by no other. One it isn't in has a
mark only when the person made it with `network_link_mark` (minor 67). Any member of a network that links with it may ask for
that; an ask waits on the founder's computer alone, so only that one marks the network it came from. `why_not` says why a link doesn't count, or why this computer would not agree to an ask:

| `why_not` | Meaning |
| --- | --- |
| `shared` | This is a shared computer, which never links networks |
| `not_agreed` | The other network's record held here does not name this one |
| `no_mark` | This computer isn't in the other network and the person has not marked it, or it knows that id under another founder; or it joined either of the two (from minor 71) and the person has not said that one's scope yet; or it can't read what it keeps of that network. In an ask this computer made, that it left the network it asked |
| `other_scope` | One is internal here and the other external |

A later minor may add a word; an app treats one it doesn't know as *doesn't count*. `network_link_request` and
`network_link_accept` refuse for the same reasons, with `a shared computer never links networks`,
`this computer isn't in that network, so it has no mark for it`, `say whether the network this computer joined is internal or
external first` (minor 71) and `an internal and an external network never link`.
So a founder who isn't in the asking network marks it first (minor 67), and then agrees. `network_link_decline` and
`network_link_unlink` work whatever the marks say, on a shared computer too, which then tells the other network nothing.

**Marking a network this computer isn't in** (minor 67, SECURITY N7 and N15). `network_link_mark` takes the `entry` of a link
or of a waiting ask of `network`, and `scope`: `internal` or `external`. It answers `confirming: true` and waits for the person as a
changed mark does (§ *Posts held for review*, *Changing a mark*). Radio's alert names both networks, this computer's mark of
its own one, the other founder's fingerprint, the `entry`, the mark now and the new one. It also says when the network was marked external
while this computer was in it, when `network` links with that id under another founder or recovery key already, and when it asked to link. A network has one mark, which counts for every link here with that `entry` and for no
other: under a new founder or recovery key it has none until the person makes another, and that one ends the first, as the alert says. Joining the network drops the mark. Radio keeps the newest 100. There is no op that
takes one off: marked the other way, the link doesn't count. Read `network_link_list` to see that it was made. Refused
when asked: `the network isn't linked with that one, and hasn't asked it` for an `entry` that is neither,
`this computer has no record of that network under that founder` while none has arrived, or once the newest one names another founder,
`this computer has that network in its own list, and its mark there counts` for one it is in, or was removed from and has
not left, `that network was personal here; it can't be another kind` for the id of a personal network it left,
`this computer still holds rooms of a network with that id, and not that network's keys` as for a join,
`a network's scope is internal or external`, `not a scope`, and `a shared computer never links networks`, at its command line too.

**Rooms the two share** (minor 68, SECURITY N1, N4, N5, N7 and N8). `create_room` and `deliberation_convene` take
`shared_with`, the id of the network linked with the room's own. It is fixed when the room opens, as `network` is, and the
room still belongs to `network` alone. Only a computer that is in both networks opens one, and only while the link counts
there. Refused after the checks of `network`: `a room of this computer alone is shared with no network` for a `local` room,
`not a network`, `no such network`, `that network was left` and `this computer was removed from that network` for the other
one, `those two networks aren't linked` until both founders have signed, and
`an internal and an external network never link` when this computer marks the two apart, `say whether the network this computer joined is internal or external first` (minor 71), and `the link is not with that network as this computer knows it`
when the link names that id under another founder or recovery key, or what this computer keeps of it can't be read. A shared computer opens no room.
Asked again when a room that waited is approved or confirmed.

- **Who may be in it.** `room_invite` takes an accepted computer of the room's own network as before. One of the linked network
  only comes in while the link counts, and when this computer holds a card that shows it is a member there: one its founder or an
  admitter signed. The founder needs none. When this computer founded that network or admits to it, it signs the card at once (minor 70). Else, for one it
  knows as a member there, Radio asks that network's founder and admitters in the background, and answers
  `the linked network was asked to show that the computer is its member; invite it again in a minute`. It asks again every ten minutes until the card is here, the link stops counting, that
  computer is no member there any more as far as this one knows, or Radio restarts. The same request asks the person to let the computer in once the card is here. Of several asked for at once, each card that is missing is asked for, and nobody comes in until all are here; the answer doesn't say whose is missing. For any other it answers `that computer is not a member of the network, and no card shows it is one of the linked network`.
  Radio renews the cards of those in the room, of both networks, after a week, but for this computer's own; one counts for two. A computer that
  either network removed, as far as this one knows, answers `that computer is not a member of the network`, card or not. That goes by
  the id asked for: a computer has another in each network, and Radio can't tell that the two are one. Also refused is
  this computer's own id in the linked network: `that is this computer, which is in the room already`.
- **Who writes there.** A member that an app bound to either network, and is not held for it (§ *Posts held for review*).
  Once the link stops counting here, or, where the room is kept, this computer leaves the linked network, the room is read only. A member's post, status line or turn is
  held for the person (minor 74, § *Posts held for review*). Every other write but an invitation or a removal, the person's own too, answers
  `the link between the room's two networks doesn't count here, so the room is read only` (minor 72). The room takes writes again once the link counts.
  While a write into it is held, an invitation of a member of the room's own network answers `the room has writes waiting for approval`, as in any room.
  A deliberation there keeps its record as it is, and a time box that ran out meanwhile ends it once the room takes writes again.
- **Where it goes** (minor 72). The computer that opened it sends it to each participant over the network the two have in common,
  after the cards that show who in it is of the other network, and only while that computer is in both and the link counts there. What names somebody
  whose card is still to be signed waits, for the participants of the other network. Each side sees that computer under the id it has in their own network. A participant's Radio takes
  the room only while the link counts by its own marks and each computer named in it is shown to be of one of the two; what somebody wrote who
  was removed from either by then is left out, and doesn't come later. A participant with a Radio older than link minor 25 gets nothing of it.
  A computer in only one of the two networks keeps the room under that one, whichever it belongs to: `network` is the network
  it came through and `shared_with` the other.
- **What comes back** (minor 73). A post or a status edit on another computer in the room waits for the one that opened it, as in any room kept
  elsewhere, and goes over the network the two have in common. That computer takes it only while it is in both networks, the link counts by its own marks,
  and the one who writes is in the room, is a member of that network and was removed from neither as far as it knows; anything else it answers as a room it doesn't have, and the
  write is refused for good. On a computer where the link doesn't count a member's write is held, what members had waiting there too (*Who writes there*, above). What the person
  wrote goes on waiting, for up to 24 hours, and goes once the link counts again. What a computer of one network writes reaches the other within seconds. The lower of the two networks' rates holds in the room, for everyone, so an app may be held to less than
  `network_rate` says of its own network.
- **Who is from which** (minor 75). In `read`, `status` and the answers of `room_invite`, `room_remove` and `room_participant_list`, each `participant` of such a room says its `network`.
  This computer goes by its own lists of members and, for a network it isn't in, by the cards its founder and admitters signed, never by what the room's home says. So `network` is
  absent when neither shows that computer, or both networks removed it: of the network this computer isn't in, once the link stops counting here or a card ended. The name is the one its owner signed for that network,
  and `vouched_by` a key of that network too, its founder's or an admitter's. In one this computer isn't in, the founder's or the admitter's key may be all it knows of who vouches: show it as a key of that `network`, not as somebody of this one's.
  Of somebody there it has the name (minor 79) once the computer that opened the room has handed it over, which it does ahead of the messages, and the fingerprint alone until then or while its Radio is older. A name changed or a vouch taken back
  there comes with the next message, line or change of who is in the room that is of that person, so until then the earlier one shows. `same_fingerprint` and `duplicate_name` compare the people of both.
- **Hiding and muting** (minor 76). The founder and the moderators of the network the room belongs to do both there, on any computer that has the room through that
  network; named with the linked network's id, or on a computer that has the room through that one, both answer `a shared room is moderated only on the network it belongs to, by a computer that has it through that one`. A hide covers
  anybody's message: the computer that opened the room sends the stand-in instead to both networks, and the message to both once the hide is undone. From minor 78 it also hands the linked network's
  participants the hides and mutes themselves, so both count there for what they were already sent, in `read`, `status` and quotes. **What doesn't reach them:** a hide or a mute signed on the computer that opened
  the room, as it would show them which key that computer has in the other network, so somebody there who was already sent the message goes on seeing it until another moderator in the room hides it too; one by somebody who lost the role before it arrived or never was in the room; any, and any undo, while a participant can't be shown somebody new in the room; and any, on a computer whose Radio is older than minor 78, or than minor 81 where the linked network is the personal one (below). Else an undo reaches them, whoever did it. From minor 80 they can mute somebody of the
  linked network too, by the key that `read` shows, once that computer is or was in the room; for any other the answer is `that computer is not a member of this network, nor in that room`. The record goes to every member of the room's network and names them by a hash
  that only computers which are or were in the room can work out, so the others learn that somebody of the linked network was muted in a room, and not who. It counts there as any mute does, and the computer that opened the room refuses their writes. **A computer whose Radio is older than minor 80**
  is sent no such mute: one in the room goes on showing what they write, and when it opened the room it goes on taking it. Where the linked network is the personal one, the person's computers in the room are sent it from minor 81. `{"kind":"remove"}` still names whom it removes by key, to every member of the network, somebody of the linked network too.
- **The personal network's** (minor 77). Either of the two may be the personal network, and all of the above holds, with these differences. Only the
  computers invited take part: such a room goes to no other computer of the person's, and the personal network's own rooms still go to all of them and take no invitations.
  Its `scope` and `room_scope` are `internal`, since others are in it: the person confirms what they write there (§ *Posts held for review*), what a member drafted in
  the personal network is held, a quote leaves it only for a room of this computer or an ordinary room of the personal network, and this computer goes by the name made from its key.
  `network` is still the personal network's id, whose scope in `network_list` is `personal`. A person's computer is shown to the linked network by a card that
  the computer which founded the personal network signs. While that one is off, or has a Radio older than link minor 26, `room_invite` into a room of the linked network waits for the card; into a room of
  the personal network it asks the person at once, and if that room was opened on another computer the linked network's people get nothing new of it until the card is there.
  In `participant` a computer of the personal network has its fingerprint and no `name`. What is written into the personal network's other rooms counts toward no rate, but it does take
  up the space such a room has (§ *Rooms*). A computer marked as shared keeps nothing of the room, and one of the person's with a Radio older than link minor 26 is sent nothing of it. In one that belongs to the personal network
  nobody can hide or mute: that network has no moderators, and the person who opened the room takes somebody out instead. In one that belongs to the linked network a hide and a mute count for
  the person's computers too. From minor 81 they do so as for any linked network's participants: in what was already sent, too, and once a hide is undone the message comes in place of its stand-in.
  Before it they count only in what is sent after them, and a computer that was sent the stand-in keeps it.
- **What leaves it.** Only what the person quotes
  elsewhere leaves it (`quote_post`); a deliberation's result then says which network each seat is of, the linked one's id included, as the alert shows where there is one.

Every op but `network_link_list` and `network_link_mark` answers `only the network's founder links it with another` to anyone else, and all but
`network_link_list`, `network_link_mark` and `network_link_decline` answer `a relay change for this network is still running` while one is.
`name` is the other network's own word for itself and may be anyone's; its `founder` is a key, whose first 16 digits are
the fingerprint to compare.

## Ops in major 1

`fleet_init`, `join`, `leave`, `code_create`, `code_list`, `code_revoke`, `computer_list`, `computer_accept`,
`computer_block`, `computer_trust` and `computer_remove` are deprecated: they act on the personal network with the
`fleet` words, and stay unchanged through major 1; use the `network_*` ops.

A `network` object is `{id, name, scope, state, work_together}`, with optional `direct_port` (u16),
present while this computer allows direct connections for that internal membership, and always for a shared computer's later personal membership,
and optional `rooms_full`, `true` while the network's rooms take all the space they may on this computer (§ *Rooms*), absent otherwise; only `network_list` says it, and another op's answer leaves it out. From minor 85 `network_list` also says `admits` of
an internal or external network this computer is a member of: `true` when it lets others in there, as the founder or an admitter by the newest record it holds, else `false`. It is absent
on every other network and in every other op's answer, and when the network's own store can't be read just now, so an absent one never means no. `network_init` and `network_join` also
include the record's `version` and `founder`. The two admitter ops include `version` and
`admitters` (the list of computer keys), and the two moderator ops `version` and `moderators`; every other answer leaves both lists out. Its id is 64 lowercase hex characters. `scope` is
`personal` for this computer's own network, which is fixed; `internal` is the default mark for any
other network; `external` marks a network the person does not trust. `state` is `member`, `left` or, from
minor 52, `removed` (below); a client treats an unknown state as not a member. `work_together` is true only while this computer
marks the network internal, it is a member, and every accepted member, this computer included,
has its newest *Work together* record on over today's member list. A member admitted since
then keeps it false until each member signs again with it on the list; a list that returns to one
every member signed over counts those records again. An internal network that works together takes
app messages and computer records with app sections on its link. Otherwise it refuses both;
computer records without app sections are still taken. A network's join answer carries no computer
record with app sections, and a member serves one only while the network works together.
Since minor 28, a shared computer's personal links neither store nor serve peers' computer records
with app sections, including through join answers and gossip fetches; membership entries still carry addresses.
`fleet.db` keeps the signed form of each personal-network introduction and removal this computer
signs or applies, for the catch-up between computers (link minor 15). The catch-up digest covers only those and
the computer records this computer serves. A member let in before the upgrade that keeps the signed
form, or before this computer's own join, is in the digest only by its computer record's version,
until a peer offers the signed form; a removal from before then may never be in it. Both still reach
a newcomer in its join answer.
The network also takes files, and from minor 26 the client ops
`send`, `message` and `keep` can use it. It is always false for the personal network
and an external one, and it never governs the personal network. A computer can start internal and external networks too, and `network_scope_set` can re-mark any
non-personal member network in the index. A left network remains listed until forgotten.
The code ops also serve non-personal networks through their own stores and keys, without
starting an endpoint or making network traffic. The ops `network_code_create`,
`network_code_list`, `network_code_revoke`, `network_admitter_add`, `network_admitter_remove`,
`network_moderator_add`, `network_moderator_remove`, `network_moderate`, `network_moderate_undo`,
`network_relay_add`, `network_relay_remove`, `network_relay_weight`, `network_rate` with numbers, `network_work_together_set`
and every `network_link_` op but `network_link_list` load the network key and may answer `the link folder is not usable`, `the link key could not be read`,
`the link key is not a regular file`, `the link key belongs to another user`,
`the link key is open to others` or `the link key is damaged`.
`network_relay_list`, and `network_rate` with no numbers, read the stored record without loading the network key.
A network whose store is missing or is not a regular file answers `no such network`, without creating a store,
except that leaving still succeeds when its store or key cannot be opened or its leave cannot be signed.
`network_scope_set`, `network_code_create`, `network_code_revoke`, `network_admitter_add`,
`network_admitter_remove`, `network_moderator_add`, `network_moderator_remove`, `network_moderate`, `network_moderate_undo`, `network_relay_add`, `network_relay_remove`, `network_relay_list`, `network_relay_weight`, `network_rate`,
`network_work_together_set`, `network_direct_set`, the `network_link_` ops and a second `network_leave` refuse a left row with `that network was left`,
checked immediately after finding the row. `network_list` and `network_code_list` keep answering.
A network this computer was removed from answers `state: "removed"` from minor 52, once its Radio has heard. A member that refuses its link tells it of a removal signed with `network_moderate`, the founder's included, and so does a relay that refuses it, with the founder's signed word; a membership removal reaches it as a record. It has the same limits as a
left row, except that `network_leave` and `network_code_revoke` still work on it, and they answer `this computer was removed from that network`, as `network_join` with a code of that network does. Its rooms stay readable. A write queued before stays queued for
its day. If a moderator other than the founder signed the removal and the founder then names this computer a moderator, the network is a `member` one again and what still waits is sent. To come back otherwise, the person leaves the network, forgets it and joins with a new code.
`network_relay_known` lists or changes marks on this computer without network membership.
`network_join` with a valid `rn1.` code first checks that it names relay hints; otherwise it answers
`the join code has no address to dial`, without writing anything. It checks those hints against this
computer's marks in the existing index before making a key or contacting a relay.
Until the outside review passes, any unmarked relay answers `a relay this network uses is not marked as yours`, without writing any row to the index, network stores or rooms; opening an older index may still migrate it, as any first op does.
A member row, the personal network's own id or a later personal membership's id answers `already a member of that network`; a left
row answers `that network was left`, and a removed one `this computer was removed from that network`. Eight non-personal rows answer
`too many networks; at most 8 besides the personal one`. An unusable computer name answers
`this computer's name breaks the computer-name rule; restart Radio with --name`.
The daemon asks the inviter through only the code's gated relays, using a one-shot network link.
Today this works only through an open relay that admits keys it does not list, as the tests use.
A Radio standalone relay denies a fresh joining key absent from its registry, so it cannot reach
the inviter and the ask answers `the computer could not be reached`. Admission by the relay only for a join is not built.
An `ok` answer with `waiting: true` and no `network` means to ask again later with the same code,
and the same `name` when one was given: the computer asked keeps the first name it was sent, and this
computer keeps the one it is let in with;
the joining key is kept on this computer, apart from member keys, under `<link>/joining/<id>.key`.
An admitted answer must carry a valid signed record for the code's network, or it answers
`the join answer is not valid`. The signed record's relays pass the same gate before the daemon
stores membership. A refusal keeps the joining key so marking the relay and asking again can succeed.
After repeating the index checks, the daemon moves the key into `<link>/networks/<id>.key`, stores
the membership and adds an `internal` network row (`external` for a network forgotten while external,
*Changing a mark*). A successful answer carries `network`, including
`version` and `founder`, and starts its member link using the stored record's relays.
A store or key collision is refused without overwriting it; a failed store or index write rolls back
the new store files and tries to put the joining key back; the original write error is returned even
if that rollback fails. A crash between moving the key and committing the index row, or a failed
demotion, leaves an orphan key and store with no row. The next `network_join` for that network sweeps
them and asks with a new joining key; the person needs a new code if the old one had one use left.
This fails closed and affects availability only.
`network_computer_list` and `network_computer_accept` also serve non-personal networks, as below.
`network_computer_block`, `network_computer_trust` and `network_computer_remove` still serve only
the first personal network; any other id answers `no such network`. The legacy `join` op keeps
joining only the first personal network. Later personal memberships support only `network_list`,
`network_leave` and the personal refusal from `network_forget`; every other network op by a later
personal id answers `no such network`.

An `rn1.` code is `rn1.<network id>.<inviter key>.<secret>.<hints>`, ASCII and at most
2048 characters. The id and key are 64 lowercase hex characters. The secret is 32 random bytes,
and hints are JSON `{"relays":[...]}` with no unknown fields, at most 1024 bytes; both use canonical
base64url without padding. Hints hold at most 8 distinct relay names, each at most 256 bytes:
`https://<host>[:<port>][/<path>]`. Host labels contain lowercase letters, digits and hyphens,
never an empty label or a leading or trailing hyphen; the last label starts with a letter, so the host
is never an IP address. A port is decimal 1 to 65535 without a leading zero. A path is visible ASCII without
spaces, `?`, `#` or `@`. Userinfo and IP literals are refused. `rj1.` and `rn1.` are distinct
formats; a network code joins a non-personal network.
Hints carry the network record's relays, which the founder sets with `network_relay_add` and `network_relay_remove`.

Network code refusals include `not a code use count`, `only the founder or an admitter makes a code with more than one use`, `at most 3 join codes a day`, `too many open join codes`
and `the join code could not be made`.
Both admitter ops answer `the personal network has no admitters yet` on the personal network and
`no such network` on an unknown id. Other refusals are `only the founder changes the network's record`,
`not a computer key`, `the founder already admits`, `already an admitter`,
`too many admitters; at most 64` and `not an admitter`. A refusal leaves the stored record unchanged.
The moderator ops refuse in the same order: `no such network`, `the personal network has no moderators`,
`only the founder changes the network's record`, `not a computer key`, `the founder already moderates`,
`already a moderator`, `too many moderators; at most 64` and `not a moderator`.
`network_moderate` and `network_moderate_undo` refuse with `no such network`, `the personal network has no moderators`,
`not a computer key`, `no such room` (this computer holds no room of that id on that network), `a shared room is moderated only on the network it belongs to, by a computer that has it through that one` (minor 76), for a mute in a shared room of somebody who is no member of this network and never was in the room `that computer is not a member of this network, nor in that room` (minor 80, no refusal of an undo),
`the room's home has not sent this computer the room's secret yet` (it comes soon after the room, while the two are connected; a home older than
Radio's link minor 16 sends none), `no such message` (a hide of a message it does not hold), `this computer only has that message as hidden` (a hide of one its room's home sent as hidden), `only a moderator does that`, `the founder can't be moderated`,
`only the founder does that to a moderator`, `too many moderation records from that computer` and
`too many moderation records`. An undo also refuses with `only a hidden message or a mute can be undone`,
`nothing to undo` and `nobody undoes their own mute`. A refusal signs nothing. A relay change under way refuses neither.

The `network_*` twins keep their old ops' behavior and other answer shapes, replacing `fleet` with
`network` for init and join and adding `network` to the other answers.
Their errors replace `already in a fleet` with `already in a personal network`, `not in a fleet`
with `no such network`, `not a fleet name` with `not a network name`, `the fleet store is busy` with
`the network store is busy`, and `the fleet folder is not usable` with `the network folder is not usable`.
Their background answer says `still telling the other computers; check network_computer_list later`.
Other phrases and refusal markings stay the same.

| Op | Request fields | Answer fields | What it does |
| --- | --- | --- | --- |
| `hello` | none | `radio`, `protocol`, `majors`, `ops` | Names the daemon's version, protocol and ops (above) |
| `register` | `app`, `app_version`, `members: [member]`, each member with optional `network` (minor 33) | none | An app says who its local members are (at most 256). A member's `network` binds it to that network (§ *Members*). A member of the kind `human`, `person` or `hidden` answers `not a member kind` (the last two from minor 57), and the list before it stands. On a shared computer, a non-empty list answers `a shared computer has no members of its own`; an empty list stays allowed. |
| `create_room` | `room`, `title`, optional `network`, optional `shared_with` (minor 68), optional `author: member`, optional `drafted_from`, optional `leak_check` | none, or `held: true` and `held_id`, or `confirming: true` (minor 55) | Opens a room homed on this computer, with the network validation and refusals above; `shared_with` opens it as shared with the linked network (§ *Links between networks*). From minor 35, a named `author` must be a member (`not a member`) and not bound to another network, and a member's room may be held for the person (§ *Posts held for review*); no `author` is the person, whose room in another network waits for their confirmation (minor 55, the same section). An existing id in any network, even a hidden room, answers `the room already exists`. On a shared computer, answers `a shared computer holds no rooms of its own` before room or network checks. |
| `post` | `room`, `author: member`, `body`, optional `networks`, optional `network` (minor 56), optional `drafted_from`, optional `leak_check` (minor 34) | `seq`, or `queued: true` and `post_id` for a cached room, or `held: true` and `held_id`, or `confirming: true` (minor 44) | Adds a message (at most 4 KiB) to a room, or holds it for the person, or, for the person's own post into another network, waits for their confirmation (§ *Posts held for review*). `drafted_from` is a network id or `local` (`not a network` otherwise); `leak_check` is `passed` or `flagged` (`not a leak check result` otherwise) |
| `status_set` | `room`, `key`, `line`, `author: member`, optional `expires_at`, optional `networks`, optional `network` (minor 56), optional `drafted_from`, optional `leak_check` (minor 34) | `seq`, or `queued: true` and `post_id` for a cached room, or `held: true` and `held_id`, or `confirming: true` (minor 55) | Sets one status line in a room and logs it, or waits in the cached room's outbox, or is held for the person after the ownership check, or, for the person's own line in another network, waits for their confirmation (§ *Posts held for review*) |
| `status_clear` | `room`, `key`, `author: member`, optional `networks`, optional `network` (minor 56) | `removed`, `seq` when removed, or `queued: true` and `post_id` for a cached room, or `confirming: true` (minor 55) | Clears it and logs that, or waits in the cached room's outbox, or, for the person in another network, waits for their confirmation (§ *Posts held for review*) |
| `list_rooms` | optional `after`, optional `limit` (1 to 500), optional `networks` | `rooms: [{id, home, title, created, last_seq, network?, scope?, shared_with?}]` | The visible rooms by id, those after `after` when given, at most `limit` (500 by default); page with the last id |
| `read` | `room`, optional `since`, optional `limit` (1 to 500), optional `networks`, optional `reader: member` (minor 62) | `messages: [{seq, kind, author_host, author, body, sent_at, delivered_at?, hidden?, note?, participant?, quote?}]`, `room_network?`, `room_scope?`, `room_shared_with?`, `outbox?` | The newest `limit` messages (50 by default), or with `since` those numbered after it (500 by default), oldest first. `reader` decides what it answers of a quote (§ *Text from other networks*) |
| `status` | `room`, optional `networks` | `status: [{key, line, set_by, set_at, expires_at?, participant?}]` | The room's live status lines |
| `id` | none | `id` | This computer's link id: the public half of its key, 64 lowercase hex characters. The first call makes the key |
| `fleet_init` | `name` | `fleet: {id, name, version, founder}`, `recovery_file` | Makes a fleet with this computer as its founding member (its key is made if missing). `name` is 1 to 32 characters: a lowercase letter, then lowercase letters, digits or `-`. Writes the fleet's recovery key, once, to the file named in `recovery_file` (0600): move it into a password manager and delete the file. Fails when this computer is already in a fleet. A shared computer holding a membership answers `a shared computer founds no network`; with no fleet or network row, a valid founding clears the shared mark. |
| `code_create` | optional `name`, optional `ttl` (60 to 86400 seconds, 1800 by default) | `code`, `code_id`, `expires_at` | Makes a one-time join code for this computer's fleet. `code` is the only copy of its secret: Radio keeps a SHA-256 of it. `name` (the name rule above) only labels it in `code_list`. At most 64 codes are open at once |
| `code_list` | none | `codes: [{id, name?, created, expires_at, uses}]` | The open join codes, oldest first, without their secrets |
| `code_revoke` | `id` | `removed` | Closes an open join code |
| `computer_list` | none | `computers: [{id, name?, state, invited_by?, trusted, last_seen, shared?}]` | This computer's view of its fleet: every other computer, by name, then those removed or gone, by id. Answers `not in a fleet` while this computer is in none: a new one, or one that left or was removed. `id` is a computer's link id; `state` is `accepted` (it may connect), `pending` (introduced by a computer this one doesn't trust, and waiting for the person to accept it), `blocked` (refused here only), `removed` or `left`; `invited_by` is its inviter's id; `trusted` means a computer it invites is accepted here at once. `last_seen` is when this computer last held a live link connection to that one, in seconds since the Unix epoch, the current time while connected, kept across restarts, and `null` when it never connected or no longer keeps the computer (removed or left); it is this computer's own observation, never a value another computer sends. Radio stores it when a connection begins and when it ends, so a connection cut short by Radio stopping or the computer losing power may read the time it began. The `computer` answer of `computer_accept`, `computer_block` and `computer_trust`, and of their network forms, carries the same field with the stored value, never the current time. `shared` is `true` when an accepted computer says of itself, in the record it signs, that it is a shared computer, with nobody at it (minor 82), and is absent otherwise. Absent is no word that it isn't one: an older Radio says nothing, and what a computer said may take some catch-up rounds to arrive. It is that computer's own claim, so show it as a hint and decide nothing by it. Only the two lists carry it, never the `computer` answers. |
| `room_invite` | `room`, `computer` or `computers` (1 to 20), optional `networks` | `confirming: true`, or `participants` and `room_participants?: [{computer, own?, participant}]` | Minor 40; `computers`, and the person's confirmation, minor 84. Asks the person to add accepted computers of the room's network to the room's participants (§ *Posts held for review*): it answers `confirming: true`, and nobody is in until they confirm. When everybody named is in already it changes nothing and answers all participants, first to last, the room's opener first. `room_participants` (minor 60) is the same list in the same order with what to show each as (§ *Rooms*); it is left out when those records can't be read. Checks in order: on a shared computer, `a shared computer holds no rooms of its own`; the room lookup must find a visible room (`no such room` otherwise) homed here (`the room is homed on another computer` for a cached room) whose network is writable (`that network was left` for a left row, `no such network` for a missing row); the room must belong to an internal or external network (`the room takes no invitations` for a `local` or personal-network room); exactly one of `computer` and `computers` must be given, with at most 20 (`an invitation names 1 to 20 computers`); each must be a computer id, 64 lowercase hex characters (`not a computer id`); and each must be accepted in the room's network (`that computer is not a member of the network`, also for a computer still waiting to join), or for a shared room be a member of the linked network (minor 68, § *Links between networks*). While a write into the room is held for the person's approval, or waits for their confirmation, a new participant is refused with `the room has writes waiting for approval`, so nobody joins between the ask and the approval. A room holds at most 1,000 participants (`the room has too many participants`). One who can't come in keeps the others out too. A computer named twice counts once in the room, and so does this one, which is in already. Then come the refusals of the confirmation: `an invitation into that room already waits for confirmation`, `this computer cannot show Radio's confirmation` and `too many steps wait for confirmation`. Inviting one that `room_remove` took out lets it back in, under the same checks. An invitation has the room and its messages of the last thirty days sent to that computer; one let back in may be sent older ones, which its Radio does not keep (§ *Rooms*). Posts no room message |
| `room_remove` | `room`, `computer`, optional `networks` | `participants`, `room_participants?: [{computer, own?, participant}]` | Minor 45. Takes a computer out of a room homed here and answers the participants left, first to last. `room_participants` as in `room_invite`. The checks of `room_invite` up to the computer id come first and in its order, but for its count, with `the room has no participants` for a `local` or personal-network room; `computer` need not be accepted in the network any more. The room's own computer can't be removed (`a room's own computer can't be removed from it`), and one that was never in the room is refused (`that computer is not in the room`). Removing one again changes nothing. A write that waits for approval does not hold it up. Posts no room message |
| `room_participant_list` | `room`, optional `networks` | `participants`, `room_participants?: [{computer, own?, participant}]` | Minor 84. Says who is in a room of an internal or external network, or in a shared one, first to last, the computer that opened it first, with `room_participants` as in `room_invite`. It answers on the computer that keeps the room and on one that has a copy; a copy goes by what its home said last. The list is empty for a copy whose home has said nothing yet. It answers for a room whose network was left, too. On a shared computer, `a shared computer holds no rooms of its own`; `no such room` for a missing or hidden one; `the room has no participants` for a `local` room and for one of the personal network that isn't shared. Changes nothing |
| `computer_accept` | `computer` | `computer` | Lets a pending or blocked computer connect. `computer` is its name, as `computer_list` answers it, or its id |
| `computer_block` | `computer` | `computer` | Refuses a computer on this computer only; never sent to the others. `computer_accept` lifts it |
| `computer_trust` | `computer` | `computer` | Marks an accepted computer trusted: the computers it invites from now on are accepted here without asking |
| `resign` | `app`, optional `section`, optional `roles` | `record: {id, name, version, roles, section?}` | Re-signs this computer's record with the app's new section: a string of up to 4,096 bytes that Radio carries to the fleet's other computers and never reads. An empty `section` removes the app's section; without `section` it stays. `roles` (at most 8 names, by the computer-name rule) replaces the computer's roles; without it they stay. `radio-shared-computer` is Radio's own role, which it gives a shared computer (minor 82): naming it answers `that role is Radio's own`, and one an app set through an older Radio goes with the next change. The app must be registered; a computer holds at most 8 apps' sections (`too many app sections`), and the whole record must fit 48 KiB as JSON (`the computer record is too large`). The record's name is the daemon's name (its host name, or `radio serve --name`), which must follow the computer-name rule (`not a computer name`). A change that changes nothing keeps the record and its version; otherwise the version rises. Answers the record with this app's section. On a shared computer, answers `a shared computer's personal networks carry rooms only` before every other check. |
| `computer_records` | `app`, optional `after`, optional `limit` (1 to 256) | `records: [{id, name, version, roles, section?}]` | This computer's record and those of the computers it has accepted, by id: each one's name, the newest version this computer holds, its roles and this app's section, when it has one. A shared computer's roles hold `radio-shared-computer`; `computer_list` says the same as `shared`. With `limit` or `after` the answer is one page: the records whose ids come after `after` when given, at most `limit` (256 by default). Every page fits the 8 MiB answer. Ask first with only `limit`, then with the last id of each page as `after`, until a page holds fewer than `limit`. A `limit` outside 1 to 256 answers `not a limit`. With neither field the answer is every record, or `too many records for one answer; ask for them in pages` once they are past 8 MiB. Each page is read on its own, so a computer accepted, blocked or removed between two pages may be missed or still listed; read again from the start for the current list. A record is kept only when it is signed by the computer it names and newer than the one held; a pending or blocked computer's record is kept but not listed until it is accepted. When this computer holds an announcement newer than an accepted computer's record, a call without `after` also starts fetching that record in the background; a later call lists it. On a shared computer, answers `a shared computer's personal networks carry rooms only` before every other check. |
| `link_address_add` | `address` | `port`, `addresses` | Adds one of this computer's link addresses, the address its other computers reach it at (on a VPN, its VPN address). `address` is an IP address with no port: IPv4 or IPv6, never unspecified, multicast, broadcast or IPv6 link-local, and an IPv4-mapped IPv6 address is kept as IPv4. Anything else, a port or a name included, answers `not a link address`. At most one of each family: a second answers `this computer already has a link address of that family; remove it first`; adding one already there changes nothing. Works with or without a fleet, and leaving a fleet keeps them. `port` is the link's one fixed UDP port (7341); `addresses` is the list after the change, IPv4 first |
| `link_address_list` | none | `port`, `addresses` | This computer's link addresses and the fixed port |
| `link_address_remove` | `address` | `removed`, `port`, `addresses` | Removes one of this computer's link addresses; `removed` says whether it was there. An `address` that is not an IP address answers `not a link address`; an IP address that could never be a link address answers `removed: false` |
| `join` | `code` | `fleet: {id, name, version, founder}` | Joins the fleet of the computer that made `code` (`code_create` there): Radio dials the addresses the code carries, pinned to that computer's key, and answers once the inviter has let this computer in. Pass the code through the socket or `radio join`'s standard input, never a command line. `not a join code`, `already in a fleet`, and `the join code has no address to dial` (a code made before its computer had a link address) answer at once; `the computer could not be reached` (nothing answered, or a different key did), `the join was refused` and `the computer did not answer` come from the other computer. A code naming a network this computer left or is still in may be refused too (*Changing a mark*, **A left personal network**). Needs a link address here. A shared computer holding a membership answers `this computer is shared; join with --shared`; with no fleet or network row, a valid code clears the shared mark before dialing, even if the join fails. |
| `computer_remove` | `computer` | `delivered` | Removes another computer from the fleet for everyone. Radio signs the removal (only the computer's inviter or the founding member may) and sends it to the removed computer (when it is accepted here and has an address) and to every accepted computer it has an address for; `delivered` counts those it reached. One that was off misses it. Past 110 seconds it answers `still telling the other computers; check computer_list later` and finishes in the background, unless the daemon stops or a link address changes first. Needs a link address here. It is also broadcast on the fleet topic. |
| `leave` | none | `confirming: true` (minor 83), or `delivered` on a shared computer and where Radio has no alert | From minor 83 the person confirms it elsewhere (*Changing a mark*). Takes this computer out of its fleet: Radio signs the leave, sends it to every accepted computer it has an address for (`delivered` counts those it reached), then forgets the fleet. Past 110 seconds it answers `still telling the other computers; check computer_list later` and finishes in the background, unless the daemon stops or a link address changes first (a leave cut short that way has told some computers and may still hold the fleet here). Needs a link address here. It is also broadcast on the fleet topic. |
| `network_list` | none | `networks: [network]`, `shared` | Lists the first personal network, then later personal memberships by id, then other networks by name and id. Each later personal row has `scope: "personal"`, `state: "member"`, its fixed `direct_port`, and `name`, `version` and `founder` from its own store. A later membership removed by its peers is dropped from the list and its files are removed with the orphan-file safety checks. A later membership whose store cannot be read is listed with its index name and no `version` or `founder`. A network whose rooms are full here has `rooms_full: true` (minor 46). Also answers `shared`, whether this computer has no person at it; a computer holding later personal memberships answers `shared: true`. |
| `network_scope_set` | `network`, `scope` | `confirming: true` (minor 43); before minor 43, `network` | From minor 43 it changes nothing when asked: only the person's confirmation changes it (*Changing a mark*). Marks any non-personal member network in the index `internal` or `external`. Marking external first holds what members not bound to the network had queued for its cached rooms (§ *Posts held for review*). Before marking external, an on record of this computer is stored off and sent through the running link, waiting for delivery as `network_work_together_set` does; an error leaves the mark unchanged. When telling the others takes longer than Radio waits, the mark is made (minor 43; before it, the mark stayed as it was until asked again) while the off record keeps being delivered in the background. Marking internal never turns it on; an unknown id answers `no such network`, and a left row `that network was left`. `personal` answers `a network's scope is internal or external`; another word answers `not a scope`. Marking the personal network answers `the personal network's scope is fixed` |
| `network_init` | `name`, optional `scope` | `network` (also `version`, `founder`), `recovery_file` | With absent or `personal` scope, starts this computer's personal network, following `fleet_init`'s name and recovery-file rules. `internal` or `external` starts a network with its own key at `networks/<id>.key` and recovery file at `networks/<id>.recovery.key`, relative to the link folder, and its own store at `networks/<id>.db` beside `fleet.db`. The name follows `fleet_init`'s rule. Any other scope answers `not a scope`; a ninth non-personal network answers `too many networks; at most 8 besides the personal one`. Failure removes the files this call made. For every scope, a shared computer holding a membership answers `a shared computer founds no network`; with no fleet or network row, a valid founding clears the shared mark. |
| `network_code_create` | `network`, optional `name`, optional `ttl` (60 to 86400 seconds, 1800 by default), optional `uses` (1 to 1,000, 1 by default) | `network`, `code`, `code_id`, `expires_at` | The personal network keeps `code_create`'s `rj1.` codes and limits; `uses` other than 1 answers `a personal network's codes have one use`. A non-personal network makes an `rn1.` code with its id, the inviter's network key, a random secret and relay hints, never an IP address. More than one use is for the founder and admitters only; any other computer may make at most 3 single-use codes in any 24 hours. Name, TTL and the 64 open-code cap follow `code_create`. An unknown id answers `no such network` |
| `network_code_list` | `network` | `network`, `codes` | Lists open codes from the named network's own store, with `code_list`'s shape and order; on a left network, expired codes are omitted without deleting them; `uses` is the number of uses left. An unknown id answers `no such network` |
| `network_code_revoke` | `network`, `id` | `network`, `removed` | Closes an open code in the named network's own store. An unknown id answers `no such network` |
| `network_admitter_add` | `network`, `computer` | `network` (also `version`, `admitters`) | The founder's network key adds a computer's 64-lowercase-hex network public key to its signed admitter list, appending it and advancing the record's version. At most 64 admitters; neither the founder nor recovery key may be added |
| `network_admitter_remove` | `network`, `computer` | `network` (also `version`, `admitters`) | The founder's network key removes a listed admitter and advances the signed record's version. An empty list is returned as `[]` |
| `network_moderator_add` | `network`, `computer` | `network` (also `version`, `moderators`) | Minor 49. The founder's network key adds a computer's 64-lowercase-hex network public key to the record's signed moderator list, under the admitter ops' rules: at most 64, never the founder or the recovery key, and the record's version one higher. The new record goes to the members as every record change does. What a moderator does is `network_moderate`. A removal signed by another moderator has no effect while the computer is named, so naming one that was removed brings it back in, under a made-up name (`removed-` and part of its id) where another computer has taken its name since |
| `network_moderator_remove` | `network`, `computer` | `network` (also `version`, `moderators`) | Minor 49. The founder's network key takes a computer off that list and advances the record's version. An empty list is returned as `[]` |
| `network_moderate` | `network`, `act`: `{"kind":"remove","computer"}`, `{"kind":"hide","room","seq"}` or `{"kind":"mute","room","computer"}` | `moderation`: `{standing}` | Minor 50. The founder or a named moderator takes a participant out of the network, hides one message of a room or mutes a participant in a room. `computer` is a network public key, `seq` the message's number. This computer signs a record of it with its own network key, keeps it and hands it to every member it can reach in the background; the others read it later. Done again while this computer's own record of it stands, it signs nothing new, but for a mute of somebody of a linked network who has joined this one since, which is then signed by key too. `standing` is how many signed records of the act stand on this computer, whoever signed them; for a hide, every one of that number, even one made for another message under it. The record names the room by a hash and carries a hash of the hidden message, both made with a secret that only the room's participants are sent, so nobody else can recognise the room or check a guess of the text; someone taken out of the room still can. **What a mute does:** while it stands, the participant's writes into that room answer `a moderator muted this computer in that room` on their own computer and are refused by the room's home, and `read` leaves out what they wrote there after the newest message this computer had when it signed, on every computer that holds the record. What they wrote before stays, and lifting the mute brings the rest back. A mute that lands on a moderator holds only when the founder signed it. **What a hide does:** while it stands, `read` answers the message without its text or its author's name, on every computer that holds the record and the room's secret, and the room's home puts the same in its place in every push it makes from then on (§ *Rooms*). It counts only for the message its hash is of. Anyone's message can be hidden, the founder's included. A hide of a message this computer was only sent as hidden answers `this computer only has that message as hidden`. **What a removal does:** the computer is out of the network at every one that holds the record: links to and from it are refused and open ones close, it is sent no room and no message, what it sends is not taken, `room_invite` answers `that computer is not a member of the network`, `network_computer_list` shows it as `removed`, and no code lets its key in again. What it wrote stays, and so do the rooms it kept. It never counts against the founder, nor against a moderator unless the founder signed it, so the founder brings back someone a moderator removed by naming them a moderator. Otherwise that person joins again with a new key and a new code |
| `network_moderate_undo` | `network`, `act` (`hide` or `mute`) | `moderation`: `{standing}` | Minor 50. The founder or a named moderator undoes every record of that hide or mute that stands on this computer, whoever signed it, with one signed undo for each. A hide is undone by its number, so the message need not be held here. `standing` is above 0 when this computer may sign no more undos: the act may still hold, and another moderator can undo the rest. A removal can't be undone, and nobody undoes their own mute |
| `network_participant_block` | `network`; `computer` and `on` together, or neither | `blocked`: the 64-lowercase-hex network public keys blocked here, sorted | Minor 54. Blocks a participant of an internal or external network on this computer (`on: true`) or takes the block back (`on: false`); with neither field it answers the list. `read` and `status` then leave out what that participant wrote and set (§ *Rooms*). The block is this computer's own row and is never sent, so nobody is told, and it asks the person nothing, since it can be undone. A key needs to be no member, so one that left or was removed can be blocked, and so can one in the kept rooms of a network this computer left. It is not `network_computer_block`, which refuses a computer's link. Refusals: `no such network`, `nobody is blocked in the personal network's rooms`, `a block needs a computer and whether it is on, or neither`, `not a computer key`, `this computer can't block itself`, `too many blocked participants` (1,000 in a network) |
| `network_name_set` | `network`, `name` | `confirming: true` (minor 83); before minor 83, `network_participant` | Minor 58. From minor 83 only the person's confirmation signs it (*Changing a mark*). Signs the name this computer shows in an internal or external network with its key there, keeps it and hands it to every member it can reach in the background; the others read it later. The name is 1 to 64 bytes. Blanks at either end go, a run of them becomes one space, and it is stored in one Unicode spelling (NFC), so an app shows the name `network_participant_list` answers, not what it sent. The name this computer shows already signs nothing. A new name leaves the old one's vouches behind, and can make or end another participant's `duplicate_name`, so read the list again after one. It has nothing to do with the computer's own name or a room member's, and there is no op to go back to no name. Refusals: `no such network`, `that network was left`, `this computer was removed from that network`, `the personal network's computers go by their own names`, `not a display name` (empty, too long, or with a control or invisible character) |
| `network_vouch` | `network`, `computer`, `name` | `network_participant`: that participant, as `network_participant_list` lists it | Minor 58. The founder or an admitter signs that the participant with the network public key `computer` is `name`, and hands that on as `network_name_set` does. `name` is the one the person was shown: when the participant shows another by now, it is refused, and nothing is signed. The same vouch again signs nothing. An app offers it only once the person knows from somewhere else that the key is that person's, as from its fingerprint read out. Refusals: `network_name_set`'s of the network, `not a computer key`, `only the founder or an admitter does that`, `nobody vouches for themselves`, `not a member`, `that computer shows another name` (or none) |
| `network_vouch_remove` | `network`, `computer` | `network_participant`: that participant | Minor 58. Takes this computer's own vouch for a participant back, whatever name it was for, and hands that on. Taken back already, it signs nothing. Another admitter's vouch stays. Refusals: `network_vouch`'s but the last, and `nothing to take back` |
| `network_participant_list` | `network`, optional `after`, optional `limit` (1 to 1,000) | `network_participants`: `[{computer, own?, participant: {fingerprint, same_fingerprint?, name?, vouched_by?, duplicate_name?}}]`, in key order | Minor 58. Lists the accepted computers of an internal or external network, this one among them (`own: true`), a page at a time: those whose keys come after `after` when given, at most `limit` (1,000 by default). Ask first without `after`, then with the last `computer` of each page as `after`, until a page holds fewer than `limit`. Each page is read on its own, so one who joins, leaves or changes a name between two pages may be missed or shown as before; the flags count the whole network, not the page. In a network this computer left or was removed from it answers what this computer still holds of it, which may be nobody; one that was removed does not list itself. `computer` is the network public key. **What to show:** `fingerprint`, the key's first 16 hex digits, or all 64 with `same_fingerprint: true` when another participant's key starts the same; `name`, which the participant chose and signed itself, or no name when this computer holds none; `vouched_by`, the key of the founder or an admitter who vouches for exactly that name (the founder's when there are several); `duplicate_name: true` on every participant whose name reads the same as another's. A flag that is false is absent. **An app shows a name without `vouched_by` as unverified, marks a duplicate, and never shows a name without the fingerprint beside it.** A name is somebody else's text (§ *Text from other networks*): it may start with a combining mark or run from right to left, so an app isolates it from what stands beside it. It is not the `name` that `network_computer_list` answers. Refusals: `no such network`, `the personal network's computers go by their own names`, `not a limit` |
| `network_relay_add` | `network`, `url`, `token`, optional `weight` (1 to 100, default 1) | `network` (also `version`, `relays`, `relay_weights`) | The founder adds an HTTPS relay to a non-personal network, appending its URL and advancing the signed record's version only once registration succeeds. The token is sent once to the relay and never stored. Read it from standard input with the CLI, never argv. A URL already listed answers `that relay is already in the network's record`; a ninth relay answers `a network names at most 8 relays`. The record reaches other members once networks have endpoints. |
| `network_relay_remove` | `network`, `url` | `network` (also `version`, `relays`, `relay_weights`), `relay_told` | The founder removes a listed URL and stores the next signed record before telling the relay. For a valid URL not listed, it signs and stores the current body with its version advanced by two, leaving relays unchanged, then sends that newly signed record to unregister the network there. A relay that refuses the record is sent the one the recovery key signed to begin its epoch, when there is one, and, once it has taken that, the record again. `relay_told` is true when the relay confirms it is unregistered or answers 404, false when it cannot be reached or refuses; the stored change is kept either way. The record reaches other members once networks have endpoints. |
| `network_relay_list` | `network` | `network` (also `relays`, `relay_weights`) | Any member reads the stored relay list; an empty list is `[]`. |
| `network_relay_weight` | `network`, `url`, `weight` (1 to 100) | `network` (also `version`, `relays`, `relay_weights`) | The founder changes a listed relay's weight, signs and stores the next record, and queues it for the relays. The same weight succeeds with the current record and unchanged version. An unlisted URL answers `that relay is not in the network's record`. Set a weight other than 1 only once every relay and member of the network runs minor 20 or newer: an older one refuses the record, so its pushes keep failing and a removal cannot unregister there. |
| `network_rate` | `network`, optional `minute` and `day` (both or neither) | `network` (also `version`, `rate: {minute, day}`) | Minor 47. How often one participant may post, and as often edit status lines, in the network's rooms (*Rooms*). With no numbers any member reads it: `{"minute":20,"day":600}` until a founder sets another. With both, the founder signs and stores the next record and queues it for the members; the same rate succeeds with the current record and unchanged version. `minute` is 1 to 100 and `day` 1 to 3,000, no fewer a day than a minute; anything else answers `not a rate; 1 to 100 a minute and 1 to 3000 a day, and no more a minute than a day`, and one number alone `a rate needs both minute and day`. Checks, after the network row, the personal scope (`the personal network has no rate`), that both numbers or neither are given, a running relay change, founder authority, then the numbers. Set a rate only once every relay and member of the network runs minor 47 or newer: an older one refuses the record and every later one, so it no longer learns of changed relays or admitters. Setting 20 and 600 again does not undo that once a higher rate was set. |
| `network_relay_known` | optional `url`, optional `known` | `known_relays: [url]`; with `url`, `confirming: true` (minor 43) | With `url`, from minor 43 it changes nothing when asked: only the person's confirmation changes it (*Changing a mark*). Lists the relays marked as the person's or their household's on this computer. With `url`, absent or true `known` marks it; false unmarks it. Without `url`, `known` answers `known needs a url`. A URL must pass the relay-name rule or answers `not a relay address`; an HTTPS authority without a path gets a trailing slash, with nothing else changed. At most 64 distinct relays may be marked (`at most 64 relays are marked`); marking again keeps the first mark time, and unmarking an unmarked relay succeeds. Every list is the full canonical one, sorted ascending. This op needs the link folder, starts no link and dials nothing. |
| `network_join` | `code`, optional `shared`, optional `port` (u16), optional `name` | `waiting: true` or `network` (also `version`, `founder`) | An `rn1.` code asks through its gated relays, waits or joins a network after gating its signed record. From minor 71 it joins as `external`, with `confirming: true` when Radio's alert asks the person whether it is internal (*Changing a mark*); on a shared computer, and before that minor, as internal unless it was external when this computer forgot it; an `rj1.` code follows `join`'s personal-network rules. Pass the code through the socket or `radio network join`'s standard input, never a command line. Optional `name` (minor 63) is the name to show in the network of an `rn1.` code, under `network_name_set`'s rules: this computer signs it with its key there, the ones who let it in read it in `network_computer_list` while it waits, and once let in it is this computer's name there. Without it they see the fingerprint alone, and `network_name_set` can name it later. A name once sent can't be taken back by asking again without it, only changed with `network_name_set` once in. Before anything is written or anyone is asked, a `name` that isn't one answers `not a display name`, and one with an `rj1.` code `the personal network's computers go by their own names`. Optional `shared` defaults to false. After validating the code, checking the network it names (and, for `rn1.`, gating its relays) and before dialing, asking or storing, when no personal or other membership exists (left rows count), sets the computer's shared mark to `shared`. A shared join while this computer holds a room other than its own (the room named for it, which Radio opens at every start), a message in its own room, or a registered member answers `this computer holds rooms or members of its own; it can't be shared` without changing the mark. The mark stays if the join then fails; a change restarts the personal link. With a membership, the join must match the mark: `this computer is shared; join with --shared` or `this computer is not shared; --shared needs a computer in no network`. After the code parses and before any file, dial or mark change, a supplied `port` answers `--port is only for a shared computer's later personal network` when `shared` is false, the code is `rn1.`, or the index holds no first personal membership. With a first personal membership and the shared mark on, a shared `rj1.` join requires `port`, otherwise answering `a shared computer's later personal network needs --port <port>`. A code naming the first or an existing later personal membership answers `already in that personal network`. Port checks are, in order: 7341 answers `a network's link port must not be the personal link port`; below 1024 answers `a network's link port is 1024 to 65535`; a port held by another membership or the first personal link answers `another network holds that port`. The later membership binds the configured link addresses on that port, with its own key, store and rooms-only endpoint, no app sections, handlers or clients folder. Its join and computer record carry those addresses with that port. Personal memberships do not count against the eight other networks. A shared computer holds at most 8 later personal memberships besides the first; a ninth answers `too many personal networks; at most 8 besides the first one`, after the duplicate check and before the port checks, any file or any dial. An addressless code answers `the join code has no address to dial`; no local link address answers `this computer has no link address`; an invalid daemon name answers `this computer's name breaks the computer-name rule; restart Radio with --name`. A join answer naming another network answers `the join answer named another network`. Failure stops its new endpoint, removes every file this call made and adds no membership row. |
| `network_leave` | `network` | `confirming: true` (minor 83); before minor 83, and for a personal network on a shared computer or where Radio has no alert, `network`, `delivered` | Leaves any network, from minor 83 once the person confirms it (*Changing a mark*). The first personal leave follows `leave`'s rules, including when work continues in the background. A later personal leave uses only that membership's running node and answers its `delivered`, then stops the endpoint and removes its index row, store, store sidecars and key; when its link is down it leaves locally with `delivered: 0`. Cleanup uses the same orphan-file safety checks as `network_forget`: files may stay when a networks folder or the link folder is a link, another user's or not a folder, when a file is another user's, or when a matching entry is a folder; it never deletes outside its own folders. Other memberships keep running. For a non-personal member network, signs a leave with its network key in that network's store where it can; the leave reaches no other member until the network has an endpoint, and it is not kept to be sent later. Then sets only the index row to `left`; keeps the store, keys and rooms, with rooms read only. Failure to open its store or key or sign the leave never stops it. Answers the network object as it was before leaving (`state: "member"`); `delivered` is 0 until that network has an endpoint. A second leave answers `that network was left`. If a later personal leave times out, its endpoint is stopped and its row, key and store are removed; the answer is `left the personal network; delivery to peers was not confirmed`. |
| `network_forget` | `network` | `confirming: true` (minor 83); before minor 83, `network` | Forgets a left non-personal network, from minor 83 once the person confirms it (*Changing a mark*). Refuses malformed ids with `not a network`, missing rows with `no such network`, first and later personal networks with `the personal network is never forgotten; leave it instead`, and member rows with `leave the network first`. Deletes its rooms and their messages, statuses and deliberations in one transaction, then the index row, then the key, recovery key, store and store sidecars with the orphan-file safety checks. Room contents' bytes may stay in SQLite free pages until they are reused. For a network marked external it keeps the id, as the mark, until that network is joined again (*Changing a mark*). Records of files that arrived (`deliveries`) and members' bindings to the network stay, whatever its scope. Forget succeeds but leaves files when a networks folder or the link folder is a link, another user's or not a folder, when a file is another user's, or when a matching entry is a folder; it never deletes outside its own folders. Forget deletes `networks/<id>.recovery.key`, so a founder who forgets before moving it off the computer loses the network's recovery key. A file deletion failure comes after the row is gone, and from minor 83 only Radio's log says so; the next scoped `network_init` sweeps the remaining files |
| `network_left_list` | optional `after`, optional `limit` (1 to 1,000) | `left_networks`: `[{network, rooms, keys?, external?}]`, in id order | Minor 59. Lists what this computer keeps of networks that have no row in `network_list` any more: `rooms`, how many of its rooms are here; `keys: true` when it was a personal network whose keys are kept, so only that network is joined under the id; `external: true` when it was forgotten while marked external. A flag that is false is absent. A network has neither name nor scope here: they went with its row. Pages work as in `network_participant_list`, with the last `network` of a page as the next `after`. `not a limit` otherwise |
| `network_left_delete` | `network` | `confirming: true` | Minor 59. Asks the person to delete everything `network_left_list` shows for that network (*Changing a mark*); nothing changes before they confirm. Read `network_left_list` to see when it was done. Records of files that arrived, members' bindings to the network and quotes brought in from its rooms stay, as after `network_forget`, and the rooms' bytes may stay in SQLite's free pages until they are reused. Leaving retired this computer's link key in a personal network, so joining it again may still need a new one. Refusals when asked: `not a network`, `no such network` (nothing is kept of it), `leave the network first` (it has a row, a personal network's included), `forget the network instead` (its row says `left`), `that change already waits for confirmation`, `too many steps wait for confirmation`, and those of a computer that can't show the alert or is shared |
| `quote_post` | `from`, optional `from_network`, optional `messages: [seq]`, optional `result` (minor 65), `room`, `author: member`, optional `network` (minor 66), optional `note`, optional `assistants_may_read` | `seq`, or `queued: true` and `post_id` for a cached room, or `confirming: true` | Minor 62. Brings messages of the room `from`, in an internal or external network or one this computer has left, into `room` as one message of kind `quote` (§ *Text from other networks*). `room` is a room of this computer (network `local`) or, from minor 66, one of the personal network or of an internal one, which `network` then names, and into an internal one only from an external network. `messages` names 1 to 50 posts of `from`, in any order; without it, every post there, in a room of at most 50 posts and 1,000 messages, status changes counted. They are kept in their order in the room. `result: true` takes no `messages`: it brings in the result so far of the deliberation in `from`, a room kept on this computer, with each seat's last turn in the rounds that have finished. `from_network` is the network the app expects `from` in, as `network` is for `post`. `author` is a `human`. `note` is the person's own words, at most 200 characters, kept on one line. With `assistants_may_read: true`, and always into an internal network, it waits for the person's confirmation (§ *Posts held for review*). What `read` leaves out here, by a block or a mute, is not quoted: named, it answers `no such message`. Refusals: `only the person brings in a quote`, `no such room`, `name the network of the room the quote goes into`, `a quote goes only into a room of this computer, the personal network or an internal one`, `a quote comes only from a less trusted network's room`, `not a network`, `the room is in another network`, `no message to quote`, `no such message`, `only a post can be quoted` (a status change is not one), `a moderator hid that message` (also one `read` shows with a `note`, as a hide may mean it), `a quote holds at most 50 messages` (for a whole room, also one past 1,000 messages), `those messages are too far apart for one quote` (more than 1,000 numbers from the first to the last, both counted), `the note is too long`, `the quote is too long; pick fewer messages` (past 12 KiB as it is answered, about two of the longest messages, or 12 seats whose last turns are some 600 characters each), those of a `post` into that room, whose rate counts the quote's whole size, and those of a confirmation. With `result` also `a result is quoted whole; name no messages`, those of `deliberation_result` (`not a deliberation`, `no round has finished yet` and `a moderator hid a turn of this deliberation`), and `Radio did not number all of that deliberation's turns yet; pick its messages` for one that a seat took a turn in before minor 37 and none in a finished round since. The refusals of picked messages hold for the last turns too: one that `read` leaves out here answers `no such message`, and last turns more than 1,000 numbers apart are too far apart |
| `network_link_list` | `network` | `network_links: [{entry, network?, name?, founder?, agreed, counts, why_not?}]`, `network_link_asks: [{own, network, name?, founder?, computer, entry, to, delivered?, why_not?}]` | Minor 64. The networks that `network` links with, and the asks that wait, for any member (§ *Links between networks*) |
| `network_link_mark` | `network`, `entry`, `scope` (`internal` or `external`) | `confirming: true` | Minor 67. Changes nothing when asked: only the person's confirmation marks the network that `entry` is for, one this computer isn't in that `network` links with or that asked it to (§ *Links between networks*). For any member of `network` that has the link or the ask |
| `network_link_request` | `network`, `other` | `confirming: true` (minor 71); before minor 71, `network_links`, `network_link_asks` | Minor 64. From minor 71 it changes nothing when asked: only the person's confirmation asks (*Changing a mark*). On the founder's computer of `network`, also a member of `other`: asks the founder of `other` to link the two. Refused with `an internal and an external network never link`, `those networks are linked already`, `a network can't be linked with itself`, `too many asks to link are open; at most 8`, `too many linked networks; at most 8`, `that network has a newer founder than the one who signed this`, `that network is linked here under another founder; unlink it first` or `a network linked before isn't known on this computer; unlink it first`. Asking again starts the hand-over again |
| `network_link_accept` | `network`, `computer`, `entry` | `confirming: true` (minor 71); before minor 71, `network_links`, `network_link_asks` | Minor 64. From minor 71 it changes nothing when asked: only the person's confirmation agrees (*Changing a mark*). On the founder's computer of `network`: agrees to the ask that `computer` made with exactly this `entry`, and signs it into the network's record. `that network didn't ask to link` when no such ask waits. Also refused with `too many linked networks; at most 8`, `that network has a newer founder than the one who signed this`, `that network is linked here under another founder; unlink it first` or `a network linked before isn't known on this computer; unlink it first` |
| `network_link_decline` | `network`, `computer`, `entry` | `network_links`, `network_link_asks` | Minor 64. Drops that ask. The one who asked is not told. `that network didn't ask to link` when no such ask waits |
| `network_link_unlink` | `network`, `entry` | `network_links`, `network_link_asks` | Minor 64. On the founder's computer of `network`: ends the link with this `entry`, for everyone, and takes back an open ask to the same network. For an ask, `entry` is its `to`. `the network isn't linked with that one, and hasn't asked it` when there is neither |
| `network_computer_list` | `network` | `network`, `computers` | Personal networks follow `computer_list`. On a non-personal member or left network, lists that network's own store's computers, with the same shape and order, but never `shared`: a shared computer says what it is in personal networks alone; one that waits to be let in from an `rn1.` code carries `participant` (minor 63) as `network_participant_list` answers it: its `fingerprint`, the `name` it asked with, if any, `duplicate_name` when that reads as a member's or another waiting computer's, and never `vouched_by`. From minor 85 one this computer refused (`network_computer_block`) is listed as `blocked` and keeps its `participant`; its name flags nobody who still waits. That name is the words of someone nobody has let in yet: treat it as untrusted text, as in § *Text from other networks* |
| `network_computer_accept` | `network`, `computer` | `network`, `computer`, also `delivered` for a non-personal network | Personal networks follow `computer_accept`, letting a pending or blocked computer connect. On a non-personal member network, `computer` is the id or the name `network_computer_list` answers, made from its key (§ *Rooms*). The display name it asked with is kept and goes to the other members with it. There the founder or an admitter lets in a computer waiting to join from an `rn1.` code, or from minor 85 one refused here with `network_computer_block`, signs its introduction with the network key and sends it over the network's link to the other accepted computers. `delivered` counts how many it reached: 0 with no running link, and the newcomer still gets in when it asks again. Refusals include `only the founder or an admitter lets a computer into a network`, `that computer is not waiting to join here`, `too many admissions this hour`, `the join request is not signed`, `that network was left` and `the link stopped`. A background answer says `still telling the other computers; check network_computer_list later` |
| `network_computer_block` | `network`, `computer` | `network`, `computer` | Personal networks follow `computer_block`: it refuses a computer here only. From minor 85, on a non-personal member network, it refuses a computer that waits to join from an `rn1.` code made here, and no other: a member is put out with `network_moderate`. `computer` is the id or the name `network_computer_list` answers, and the answer's `computer` is `blocked`. The refusal is this computer's own row, is sent to nobody and asks the person nothing: the next ask of that computer ends with `the join was refused`, whatever code of this computer it brings, and that is how the person at it learns of it. The same again changes nothing. `network_computer_accept` lets it in after all, and so does another admitter it asks, whose introduction this computer takes too, so that no two members' lists differ; `network_moderate` keeps a key out for good. Refusals: `no such network`, `that network was left`, `this computer was removed from that network`, `not a computer`, `no such computer`, `the computer was removed`, `that computer is not waiting to join here` (a member too), `the founder can't be refused` (one that waits here after a recovery). Before minor 85 a non-personal network answers `no such network` |
| `network_computer_trust` | `network`, `computer` | `network`, `computer` | Trusts an accepted computer's invitations, as `computer_trust` does |
| `network_computer_remove` | `network`, `computer` | `network`, `delivered` | Removes a computer, following `computer_remove`'s rules |
| `network_work_together_set` | `network`, `on` (bool) | `confirming: true` (minor 43); before minor 43, `network`, `delivered` | From minor 43 it changes nothing when asked: only the person's confirmation changes it (*Changing a mark*). Signs this computer's record for an internal member network with the network key, stores it and sends it over the network's running link to every other accepted member. `delivered` counts them; it is 0 with no running link. The same value over the same members re-sends the stored record. Marking external through `network_scope_set` first sets an on record off through this same delivery path; marking internal never turns it on. Refusals include `no such network`, `that network was left`, `the personal network never works together`, `an external network never works together`, and the link key phrases listed with the code ops. Before minor 43 also `the link stopped`, and a background answer `still telling the other computers; check network_computer_list later`; both are now only in Radio's log |
| `network_direct_set` | `network`, `port` (u16 or null, optional) | `confirming: true` (minor 43); before minor 43, `network` | From minor 43 it changes nothing when asked: only the person's confirmation changes it (*Changing a mark*). Allows this computer's internal membership to connect directly on its link addresses at the chosen fixed UDP port, plus its network's relays. Omitted or null `port` turns it off; setting the same value succeeds unchanged. The running link is rebound as it is applied; a bind failure leaves it off and is logged, without falling back. Refusals include `no such network`, `the personal network's connection is fixed`, `that network was left`, `an external network is never direct`, `a network's link port must not be the personal link port` (7341), `a network's link port is 1024 to 65535`, `another network holds that port`, and `this computer has no link address`. For a non-null port, the no-address check comes after the personal, left and external refusals and before the port checks. `network_scope_set` to external and `network_leave` clear it. Removing the last link address rebinds relay only while keeping the mark |
| `outbox_list` | optional `network` | `held_posts: [{id, room, network, shared_with?, kind, author, body, key?, expires_at?, drafted_from?, leak_check, held_at, convene?}]` | The writes held for the person (minor 34), oldest first: every network's, or one network's (`not a network`, `no such network`). `kind` is `post`, `status` or `turn`, and from minor 35 `room` or `convene`; a status line's `body` is its line. For `room` and `convene`, `room` is the room it would open, `body` its title or question, and a convene carries `convene: {kind, n?, seats, time_box?}` as it asked them |
| `outbox_approve` | `id`, optional `body`, optional `leak_check`, optional `as: member` | `confirming: true` (minor 41); before minor 41, `seq`, or `queued: true` and `post_id` for a cached room, `deliberation` for a turn, nothing more for a room | From minor 41 it changes nothing when asked: Radio shows its own alert on this computer, and only the person's Approve there takes the step (*Posts held for review*). Sends a held write (minor 34) through the path its op takes now, and removes it in the same store transaction. A held `room` or `convene` (minor 35) is opened as this computer, with the edited `body` as its title; `as` answers `a held room is opened by this computer`, a room id taken since answers `the room already exists`, and a computer that has become shared answers `a shared computer holds no rooms of its own`. A convene's seats are checked again (`not a member`, `the member is bound to another network`) and its time box counts from the approval. `as` is the person (`human`; without `as`, the person named as this computer) or a registered member bound to exactly the room's network, or in a shared room to exactly the linked one (minor 68) (`that member is not bound to that network`); a turn is always sent as its seat (`a held turn is sent as its seat` when `as` is given). An edited `body` needs a new `leak_check` (`an edited post needs its leak check again`); its limits are the op's own. Refused with nothing sent and the held write kept: `no such held post`, `that network was left`, `that network's rooms are full on this computer` for a held write (minor 46, when asked and again when approved), a read-only room, a shared one whose link doesn't count here included (minor 74), a status line someone else now owns, a status line whose `expires_at` has passed (`the expiry is not in the future`; decline it), a seat no longer registered or bound elsewhere, and any refusal of the turn's round |
| `outbox_decline` | `id` | `confirming: true` (minor 41); before minor 41, `declined: true` | Drops a held write (minor 34); it never leaves. From minor 41 it changes nothing when asked: only the person's Decline in Radio's own alert drops it (*Posts held for review*). `no such held post` otherwise |
| `about` | none | `about: {state, started_at, version, name, protocol, installed_by, installed_version, apps: [{app, app_version, members}]}` | Names this Radio for a screen (minor 36): `state` is `running` or `stopping`, `started_at` is when the daemon started, `name` is this computer's own name (minor 38), and `installed_by` and `installed_version` come from the install record, or are `null` when there is no readable one. `installed_version` is a `major.minor.patch` version, else `null`. `apps` lists, sorted by name and at most 64, each app whose install recorded it, read from at most 256 entries of Radio's client folder; a client record whose file name differs from its `app` is left out, and a handler path is never returned. Each entry's `members` is how many members that app registered on this computer, `0` when it never registered, and absent when Radio can't read its rooms store (minor 38) |
| `log_read` | optional `after` (a cursor), optional `limit` (1 to 200, default 100) | `log: {lines: [string], cursor, more, reset}` | Reads whole lines of Radio's log (minor 36), oldest first. With no `after`, the last `limit` lines; with `after`, up to `limit` lines from that byte offset, and `more` when lines remain past them. Pass `cursor` as the next `after`. A page reads at most 1 MiB plus 64 KiB; a line longer than that is passed over, and its page answers no lines with `more` and a `cursor` that has moved on. A cursor past the log's end means the log was emptied since: the page starts from its beginning with `reset: true`. A line still being written is never returned, and each line is cut to 1,024 bytes with `…`. `limit must be 1 to 200`, or `the log could not be read` when the log is missing, a link, not a regular file or not this user's |
| `send` | `app`, `computer`, `name`, `file`, `network?` | `size` | Sends one file to this app on one computer of the fleet, named by its name or id. The app must be registered (`the app is not registered`) and the link directory must be set (`the link is not set up`). Starts the link first; needs a link address here (`this computer has no link address`) and a valid daemon name (`this computer's name breaks the computer-name rule; restart Radio with --name`). `file` must be absolute (`the file must be an absolute path`), and `name` must be 1 to 128 bytes, each in `A-Z a-z 0-9 . _ -`, not starting with a dot (`not a file name`). A final link or a file that cannot be opened answers `the file could not be opened`; a non-regular file answers `not a regular file`; over 64 MiB answers `the file is larger than 64 MiB`. The computer lookup answers `not in a fleet`, `not a computer`, `no such computer` or `the computer was removed`; a computer not accepted here answers `the computer is not let in`, and one without addresses answers `no address is known for that computer`. A dial that fails answers `the computer could not be reached`; a missing or invalid answer answers `the computer did not answer`. A refusal answers `that computer refused the file`, `that app takes no files on that computer`, `a file with that name is already there`, `that computer is busy; try again`, `that app's folder on that computer is not usable`, `that computer could not write the file`, `that app's folder on that computer is full` or `that computer has no room for the file`. A source that grows, shrinks or becomes unreadable answers `the file changed while it was sent`. A stopped link answers `the link stopped`; the outer wait answers `the send did not finish in time`. Rare local faults answer `the fleet store is busy`, `fleet.db could not be read` or `not a computer key`. The answer comes within 135 seconds, served beside other clients; at most 4 sends wait at once, and a fifth answers `too many sends at once; try again`. If its answer thread cannot start, it answers `the send could not be started`, and nothing was sent. The client waits 150 seconds. A send in flight when Radio stops gets no answer. The other computer answers only after it has written the file, so a send that got no answer, or answered `the send did not finish in time`, `the computer did not answer` or `the link stopped` after the whole file went out, may still have landed. `size` is the number of bytes sent. With `network`, this op uses that non-personal network's running link and its members, never starts the personal link, and is refused before anything is sent with `no such network`, `that network was left`, `the personal network never works together`, `an external network never works together` or `that network does not work together`; no running link answers `the link stopped`. A member with no addresses is reached through the network's relays, so `no address is known for that computer` does not apply. On a shared computer, without `network`, answers `a shared computer's personal networks carry rooms only` before the registration check; with `network`, the existing checks apply. |
| `delivery_folder_set` | `app`, `folder`, optional `personal_only` (minor 48) | none | Radio makes a dedicated folder, mode 0700, for this app to take files in on this computer, with or without a fleet; leaving a fleet keeps it. The app must be registered (`the app is not registered`) and installed (`the app is not installed`), and the link directory must be set (`the link is not set up`). `folder` must be absolute (`the folder must be an absolute path`) with a normal last component (`not a folder name`), after trailing slashes are stripped. The path must not exist (`the folder already exists; name a new one`); setting the same path again is fine only while it is still the folder Radio made for this app, recorded by device and inode. A path held by another app answers `that folder is another app's`; a folder Radio cannot make or open answers `the folder could not be made`; a folder it made but cannot record answers `fleet.db could not be written`, and the new, empty folder is removed. A registered app whose name is not 1 to 64 of `a-z 0-9 . _ -`, starting with a letter or digit, answers `the app is not installed`. Changing the path makes a new folder and leaves the old folder and its files as they are. With `personal_only: true` the app takes files from the person's own computers only, and a computer of an internal network is answered `that app takes no files on that computer`; `false` takes both. Left out, the app keeps the choice it made before, which starts as `false`; `delivery_folder_clear` forgets it, and so does Radio when it starts while the app is not installed, so an app that wants the choice sends it every time. A refused request changes nothing |
| `delivery_folder_clear` | `app` | `removed` | Clears only this app's delivery-folder row, leaving the folder and its files; `removed` says whether one was set. The app must be registered (`the app is not registered`) and the link directory must be set (`the link is not set up`). Works with or without a fleet |
| `deliveries` | `app`, optional `after` (0 by default), optional `limit` (100 by default) | `deliveries: [{id, computer, key, name, size, at, network, scope}]` | Lists only this app's arrivals in id order, strictly after `after`, at most `limit`. The app must be registered (`the app is not registered`) and the link directory must be set (`the link is not set up`). `limit` must be 1 to 500 (`not a limit`); `after` must be a non-negative integer (`not a request`). `computer` is Radio's name for the sender, `key` its authenticated endpoint id in hex, `name` the landed file name, `size` its bytes and `at` seconds since the Unix epoch. `network` is the 64-hex id of the network the file arrived on (empty for an arrival recorded before minor 25) and `scope` is `personal` or `internal`. Radio keeps the newest 10,000 arrivals per app. Works with or without a fleet |
| `message` | `app`, `computer`, `body`, `network?` | `reply`, `exit` | Sends this app's message to its recorded handler on an accepted computer, named by name or id. The app must be registered (`the app is not registered`) and the link directory set (`the link is not set up`). Starts the link first, with the same address, daemon-name, computer-lookup, dial and stopped-link checks as `send`. `body` is a JSON string of 1 to 8,192 decoded bytes (`the message is empty`, `the message is larger than 8 KiB`); the 16 KiB request-line cap applies first. A refusal answers `that app takes no messages on that computer`, `that computer is busy; try again`, `the clocks on the two computers differ by more than 2 minutes`, `that computer refused the message`, `that app's handler did not finish in time` or `that app's handler gave an unusable reply`. A missing or invalid answer answers `the computer did not answer`. Nothing is kept to resend. The answer comes within 45 seconds, served beside other clients; at most 4 messages wait at once (`too many messages at once; try again`), independently of sends. The outer wait answers `the message did not finish in time`; the client waits 60 seconds. If its answer thread cannot start, it answers `the message could not be started`, and nothing was sent. `reply` is the handler's stdout string and `exit` its integer exit code, or 128 plus the signal number when a signal ended it. With `network`, this op uses that non-personal network's running link and its members, never starts the personal link, and is refused before anything is sent with `no such network`, `that network was left`, `the personal network never works together`, `an external network never works together` or `that network does not work together`; no running link answers `the link stopped`. A member with no addresses is reached through the network's relays, so `no address is known for that computer` does not apply. On a shared computer, without `network`, answers `a shared computer's personal networks carry rooms only` before the registration check; with `network`, the existing checks apply. |
| `keep` | `app`, `computers: [string]`, `network?` | `kept: [{id, name?, state}]` | Replaces this app's kept list, in the supplied order with duplicates removed; `[]` lets them all go. The app must be registered (`the app is not registered`), then the link starts with `send`'s setup, address and daemon-name checks. At most 64 entries (`too many computers to keep; at most 64`), each a computer name or id; lookup answers `not in a fleet`, `not a computer`, `no such computer` or `the computer was removed`, and a computer not accepted here answers `the computer is not let in`. Any error leaves the list unchanged. A stopped link answers `the link stopped`. Returns immediately without waiting for a dial. `state` is `connected`, `dialing` or `failed`; `name` is omitted when unknown. Kept lists are in memory only: an app sends `keep` again after Radio restarts, or after `link_address_add` or `link_address_remove` changes the link's addresses (the link restarts). Radio keeps the union of all apps' lists, heartbeats every 15 seconds, fails after 45 seconds without a successful heartbeat, and retries after 1 second, doubling to at most 60 seconds, starting over once a connection has stayed up for 15 seconds. A connection with no use or keep closes after 10 minutes. With `network`, this op uses that non-personal network's running link and its members, never starts the personal link, and is refused before anything is sent with `no such network`, `that network was left`, `the personal network never works together`, `an external network never works together` or `that network does not work together`; no running link answers `the link stopped`. A network's kept lists are dropped when it stops working together or is marked external, so none stay kept there for the refused `keep` to let go; an app sends `keep` again once the network works together again. A member with no addresses is reached through the network's relays, so `no address is known for that computer` does not apply. On a shared computer, without `network`, answers `a shared computer's personal networks carry rooms only` before the registration check; with `network`, the existing checks apply. |
| `kept` | `app`, `network?` | `kept: [{id, name?, state}]` | Reads this app's kept list with the shape and states above. The app must be registered (`the app is not registered`); if the link is not running, answers `kept: []`. Does not start the link or wait for the network. With `network`, it reads that non-personal network's running link, never starts the personal link, and is refused with `no such network`, `that network was left`, `the personal network never works together` or `an external network never works together`; reading does not require work together, and no running link answers `kept: []`. |
| `deliberation_convene` | `room`, `title`, `author: member`, `kind`, optional `n`, `seats: [member]`, optional `time_box`, optional `network`, optional `shared_with` (minor 68), optional `drafted_from`, optional `leak_check` | none, or `held: true` and `held_id` (minor 35), or `confirming: true` (minor 55) | Opens a room homed on this computer as a deliberation (below), with the network validation and refusals above and `shared_with` as in `create_room`. One the person convenes in another network waits for their confirmation (§ *Posts held for review*). `author` and every seat must be members (`not a member`). `kind` is `list` or `text` (`not a deliberation kind`); a `list` needs `n`, its length, 1 to 12 (`a list deliberation needs n from 1 to 12`), and a `text` takes none (`a text deliberation takes no n`). `seats` are 2 to 24 members with different names (`a deliberation needs 2 to 24 seats with different names`), each name holding only letters, digits, spaces and `. _ : / ( ) -` (`a seat's name may hold only letters, digits, spaces and . _ : / ( ) -`). `time_box` is `15m`, `1h` or `deadlock` (`a time box is 15m, 1h or deadlock`); absent, the deliberation runs until it has an outcome unless `deliberation_time_box` sets a box later; `deadlock` runs until it has an outcome and takes no later box. An existing room id in any network, even a hidden room, answers `the room already exists` |
| `deliberation_turn` | `room`, `author: member`, `body`, optional `networks`, optional `drafted_from`, optional `leak_check` (minor 34) | `seq`, `deliberation`, or `held: true` and `held_id`, or `confirming: true` (minor 55) | Posts a seat's turn, or holds it for the person once its round would take it, or, for the person's own turn in another network, waits for their confirmation then (§ *Posts held for review*): `body` (at most 4 KiB) is added to the room as a post and must hold a deliberation block (below). Refused `not a member` or `not a seat`; `the deliberation is closed` once it has an outcome or its time box has run out, `the deliberation has had its 50 rounds` after round 50, `this seat has already posted in this round`, and `the turn holds no valid deliberation block`, which never quotes the body. A turn that fails adds no post and counts no block; it may still end a deliberation whose time box has run out (below), as a read would. The last seat's turn steps the round. Answers the post's `seq` and the deliberation after the turn |
| `deliberation_state` | `room`, optional `networks` | `deliberation: {kind, n?, seats, round, posted, outcome, time_box?, time_box_ends?, expired?, turns?}` | The deliberation's kind, `n` for a list, its seats, the number of rounds stepped, the seats that have posted in the open round, `outcome`: `open`, `agreed` or `deadlock`, the `time_box` asked at convene or set later, when one was, and `expired: true` once that box ran out while the deliberation was open. `time_box_ends` (minor 37) is when a `15m` or `1h` box ends, in seconds since the epoch, on every view of a boxed deliberation, open or ended; it is absent with no box or `deadlock`. `turns` (minor 37) lists, for each round with a counted turn, `{round, seqs}`: the seqs of the room messages that counted as that round's turns, rounds and seqs ascending, the open round included. A seat's post that did not count as a turn is never listed; a deliberation convened before minor 37 lists none of its earlier turns. A room that is not a deliberation answers `not a deliberation` |
| `deliberation_result` | `room`, optional `networks` | `result`, `markdown` | The proposal after the newest round: `result` is `{label, outcome, kind, answer, groups: [{members, weight, answer}], dissent: [{member, holdout, objections}], trajectory: {D, rounds}, authors: [{kind, name, network}]}`, and `markdown` the same as a document with every answer and objection fenced. `authors` (minor 33) lists every seat in seat order with its network: the room's network id, or `local`, and in a shared room the linked network's id for a seat that was bound to that one when it was convened (minor 68). Before the first round it answers `no round has finished yet`, and while a moderator's hide stands on one of its turns, or on a post a seat made before the first turn Radio kept a number for, `a moderator hid a turn of this deliberation` |
| `deliberation_time_box` | `room`, `author: member`, `time_box`, optional `networks` | `deliberation` | Sets the time box once on an open deliberation convened without one, counted from now. Checks in order: `author` must be a member (`not a member`); `time_box` must be `15m`, `1h` or `deadlock` (`a time box is 15m, 1h or deadlock`); the room lookup must find a visible room (`no such room` otherwise) whose network is writable (`that network was left` for a left row, `no such network` for a missing row), the author must not be bound to another network (`the member is bound to another network`, minor 33), and the room must be a deliberation (`not a deliberation`); it must have no outcome and not be expired (`the deliberation is closed`); it must have no box yet (`the deliberation already has a time box`), including one asked as `deadlock`. Answers the same view as `deliberation_state`, with the new box. Posts no room message |
| `deliberation_step` | `room`, `author: member`, optional `networks` | `deliberation` | Steps the open round with the seats that have posted. Checks in order: `author` must be a member (`not a member`); the room lookup must find a visible room (`no such room` otherwise) whose network is writable (`that network was left` for a left row, `no such network` for a missing row), the author must not be bound to another network (`the member is bound to another network`, minor 33), and the room must be a deliberation (`not a deliberation`); `author` must be one of its seats (`not a seat`); it must have no outcome and not be expired (`the deliberation is closed`); it must be under 50 rounds (`the deliberation has had its 50 rounds`); at least one seat must have posted in the open round (`no seat has posted in this round`). Answers the same view as `deliberation_state`, after the step; it stays open unless the step gives an outcome. A silent seat carries its earlier block, if any, for distance but never fresh agreement; a seat that never posted has no block and maximum distance. Posts no room message |

After add's token-shape check, all four relay ops require a member network: a left network answers `that network was left`,
a personal one `the personal network has no relays`, and an unknown id `no such network`.
Add, remove and weight require the founder's key (`only the founder changes the network's record`).
Add checks the token before any store read: it must be `rt1.` followed by 64 lowercase hex
characters, otherwise it answers `not a relay token` without sending it.
Add, remove and weight reject URLs outside the relay-name rule with `not a relay address`.
Add and weight check the weight immediately after the address: outside 1 to 100 answers `not a relay weight; 1 to 100`.
Weight checks, after the network row, personal scope, a running relay change, founder authority, address, weight, then whether the relay is listed, in that order.
Every answer that includes `network.relays` includes `network.relay_weights`, one integer per URL in the same order, including 1s.

The signed network body has optional `relay_weights`: absent or empty means every relay weighs 1; otherwise its length equals `relays` and each integer is 1 to 100. A non-empty all-1s list is invalid, giving one spelling per meaning. A record carrying weights is refused by a Radio or relay older than minor 20; a record whose relays all weigh 1 is unchanged.

The signed network body has optional `rate: {"now": {"minute", "day"}, "highest": {"minute", "day"}}`, last in the body: absent means 20 a minute and 600 a day, always. `now` is the rate a room's home takes writes at; `highest` is the most a minute and the most a day ever set, 20 and 600 or more, which a receiver keeps messages at. Each `minute` and `day` is 1 or more with no fewer a day than a minute, `highest` is no lower than `now`, and a `rate` that says what absent says is invalid, giving one spelling per meaning. A rate above 100 a minute or 3,000 a day is valid and is held to those numbers by every Radio, whatever the record says. A record carrying a rate is refused by a Radio or relay older than minor 47.

The signed network body has optional `links`, at most 8 different values, each the SHA-256, in lowercase hex, of `b"radio network link 1\n"` and the compact JSON array of another network's id, epoch, founder key and recovery key. Two networks are linked while each one's newest record names the other. Minor 64's ops set and list links (§ *Links between networks*).

A member's home relay uses integer scores: for each URL `u` of weight `w` and each `k` in `0..w`, take the first 8 bytes as a big-endian `u64` of SHA-256 of `b"radio relay home 1\n" || member's 32 public-key bytes || (u.len() as u32).to_be_bytes() || u's UTF-8 bytes || (k as u16).to_be_bytes()`. A relay's score is its highest entry score; rank scores descending, breaking an exact tie by URL bytes ascending, independently of record order. The first relay is home, the second fallback; zero relays gives neither and one gives no fallback.

While a relay change is running, another relay change, admitter or moderator change, asking for, agreeing to or ending a link, non-personal leave or
forget for that network answers `a relay change for this network is still running`, after the
op's existing network-row checks. At most 4 relay workers run across all networks; a fifth add or
remove answers `too many relay changes at once; try again` before any store change.
Leaving or forgetting a network tells no relay; remove its relays first.
Registration sends the signed next `record`, `records` (the stored network chain plus that next
record, oldest first), `history` entries `{under, record}`, token and founder's proof. The last
chain link equals `record`; each zero-based `under` index names the network record current when
that membership record was applied, and indices never decrease. The relay verifies every chain
link and replays each entry under its named link; live changes still use the current record.
A history over 4,096 entries, a chain over 1,024 links or a request body over 1 MiB answers
`the network's history is too large for a relay`; the store's history refusals pass through.
A spent or rejected live token answers `the relay did not take the token`, an existing registration
`the network is already on that relay`, and another refusal `the relay refused the network`.
An update refusal answers `the relay refused the record` inside the removal worker and makes
`relay_told` false. A failed connection or timeout answers `the relay could not be reached`, an
answer over 65,536 bytes `the relay's answer is too large`, and an unreadable successful update answer
`the relay's answer is not understood`. A registration status of 201 succeeds regardless of its
body; any other 2xx answers `the relay refused the network`. These are fixed phrases; no relay answer body is returned.
If the local record advanced during registration, storing the next record answers
`the network's record changed meanwhile; try again`. Add failures leave the stored record unchanged.
A relay may still have taken the registration when its answer was lost; `network_relay_remove`
with that unlisted URL signs and stores the current body two versions ahead, leaving relays
unchanged, then sends it to unregister the network there. The registration can be at most one
version ahead of the store, so this removal is strictly newer.
HTTPS sends the token straight to the relay without a proxy, checks certificates with the
platform verifier, follows no redirects, and has a 10-second
connect timeout and 30-second total timeout. A removal takes up to three requests, when the relay had missed a recovery.
The client waits 60 seconds for add and 120 for remove.

Files: a file goes to one app on one computer of the fleet, up to 64 MiB, only when
that computer answers now. Nothing is kept to resend. It lands in the folder that app
set on that computer, as its own name, mode 0600, never over another file and never
through a link; `deliveries` lists what arrived, including its network and scope.
An internal network that works together also takes files into the app's own delivery folder,
under the same reservation limits; other networks refuse files with `not_together`. That
folder's 64 files, its 1 GiB and its names are then shared with that network's computers, which
can use them up. An app that wants files from the person's own computers only sets its folder with
`personal_only: true` (minor 48): no other computer's file is written there, or counts against it.
Files that landed before the choice stay until the app moves them, and one already arriving when
the choice is made may still land.

App messages: before running anything, the target checks the accepted sender, destination and app name, the 8 KiB body cap, the sender's time within 120 seconds either way, and a 32-character lowercase hex id not seen from that sender for 300 seconds (at most 1,024 live ids per sender, refusing rather than evicting when full).
The handler is only the executable recorded at install, checked again before each run, invoked as `[handler, "message"]` with the body on stdin and working folder `/`.
Its environment contains only `PATH=/usr/bin:/bin:/usr/sbin:/sbin`, the daemon's `HOME`, `RADIO_FROM_KEY`, `RADIO_FROM_NAME` (Radio's name for the authenticated sender, or its key), `RADIO_MESSAGE_ID`, `RADIO_NETWORK` (the 64-hex id of the network the message arrived on) and `RADIO_SCOPE` (`personal` or `internal`).
On an internal or external network, `RADIO_FROM_NAME` is made from that member's key (minor 61; before, it was a name that member chose), so a handler that decides by sender keys on `RADIO_FROM_KEY` together with `RADIO_NETWORK` and `RADIO_SCOPE`, never on the name.
At most 4 handlers run at once and 1 per sender; the process group is killed at 30 seconds or when stdout exceeds 4,096 bytes.
A reply must be UTF-8, at most 4,096 bytes and 8 lines (a final newline does not add a line), containing only printable characters, newline and tab, excluding the invisible characters that room text replaces with spaces.
Refusals go to `audit.log` without the body, id or reply.

Deliberations: a deliberation is a room whose seats work one question out in rounds, by the
protocol of `radio-panels`, and Radio keeps its state and its result. Radio runs no app: a seat's
turn is posted by whichever registered app lists that member. Each turn is a room post ending in a
fenced block that opens with a line of three or more backticks and the word `deliberation`, holding
one `key: value` per line: `position` (`propose`, `agree` or `object`), then for a `list`
`items: [<up to n strings of at most 120 characters>]`, or for a `text` `draft: "<at most 1,500
characters>"` (needed unless agreeing) and, when agreeing, `agree_with: "<a draft id>"`, a draft
id being `<seat name>.r<round>` of an earlier round's draft, and for a `text` only, optionally
`ratings: {"<another seat's name>": <0 to 10>}`; and for either kind, optionally
`objections: "<at most 600 characters>"`. Radio cleans the body as it cleans any post (controls and
invisible characters become spaces) before it reads the block, so the block it counts is the one
the room shows. Each value the block decodes (`draft`, `objections`, each `items` entry) is cleaned
the same way after it is read, so an escaped character the room strips is stripped too; an item
left empty refuses the turn, and items left equal count once.
Values are JSON. Only the last complete block counts. The last seat's turn steps the round,
or `deliberation_step`, which steps it with the seats that have posted.
The deliberation is `agreed` when, in that round, every seat but the holdouts (seats that
stopped moving while the others moved closer) agreed on one answer (for a `list`, the same `n`
items; for a `text`, the same draft) and those seats are more than half of all seats, and
`deadlock` after four rounds in a row in which the seats did not move closer. The
result is a proposal for the people the seats act for, never a decision. A seat with no valid block
is too far from every other seat to share a group (the greatest distance for a `list`, at least
0.5 for a `text`), so it is a group of its own, its `weight` its round weight over the number of
seats (0.5 of two equally weighted seats) and its `answer` `[]` for a `list` or `null` for a
`text`. `dissent` lists every seat outside `groups[0]` and every holdout,
with `objections` `""` for a seat with no block. Groups sort by weight, then size, then the seat
order of their first member, so on a tie a silent seat's group can come first and put every seat
that posted in `dissent`. In `markdown`, a `null` answer (the result's `answer` unless `agreed`, or
a `text` group with no draft) reads `None`. A deliberation
with a `time_box` of `15m` or `1h` ends when that much time has passed since it was convened, or since
`deliberation_time_box` set it: Radio
steps the open round with the seats that have posted in it, if any, and the deliberation takes no
more turns, its outcome what that step decided (usually `open`) and its result the newest round's.
A deliberation convened without a box can take one once while open.
Radio applies the time box when an op reads or turns the deliberation, so `deliberation_state` shows
it ended once the time has passed. After 50 rounds with no outcome a deliberation stays `open` and
takes no more turns. A plain
`post` in a deliberation room is a room message, never a turn: only `deliberation_turn` counts, and
`deliberation_state` says who has posted in the open round.

A message's `kind` is `post`, `status_set`, `status_clear` or, from minor 62, `quote` today; a later minor may add kinds, so a
client reads it as a word. Times are seconds since the Unix epoch.

A join code is one line: `rj1.<fleet id>.<inviter id>.<secret>.<hints>`, where the fleet and inviter ids are 64 lowercase hex characters, the secret is 32 bytes and the hints are a JSON object `{"direct": ["<ip>:<port>", …]}` listing exactly the inviting computer's link addresses on the fixed port when the code was made (none when it had none), both in unpadded base64url. Treat it as a password: pass it on standard input or through the socket, never on a command line, and never log it.

A computer's record is signed by that computer's own key and carries its name, its link id, its roles, the addresses it can be reached at and one section per app (at most 8). Radio gives one role a meaning, `radio-shared-computer`, which only it sets. Radio checks the signature and the version of every record it receives and carries the sections without reading them, so an app's section is for that app on the other computers to parse. Sections are not secret: peers that take sectioned records hold them; a shared computer's personal links refuse those records.

Every read goes through the socket: the daemon is the only process that opens its rooms store. The
exact field names and types of each op are `radio-client`'s types. A host that forwards
another program's JSON can use `radio_client::call_json`, which parses it into those types first and sends
nothing they refuse. `contract/v1/` holds a fixture per
op but the three file ops (`send`, `delivery_folder_set`, `delivery_folder_clear`),
whose requests `crates/radio-client/tests/contract.rs` round-trips instead; the fixtures are
replayed against a real daemon and through `radio-client`'s types, so a minor that would break an
older client fails its test. Fixtures 62 to 74 replay in order on a fresh daemon, separately from
the older fixtures, with `<network>` replaced by the personal network's id from `network_init`.
Fixture 75 replays on another fresh daemon and starts an internal network.
Fixture 90 replays separately with a registered app and a personal arrival, including its network and scope.
Fixture 91 replays on a fresh daemon with a registered app and refuses a send on an unknown network.
Fixtures 78 to 84 replay together on a fresh daemon with an internal member network, whose id replaces `<network>`.
Fixture 84 runs before 83 so it tests the left room before forgetting deletes it.
Fixture 88 replays on a fresh internal one-member network; fixture 89 replays on a fresh personal network.
Fixtures 92 and 93 replay separately on fresh internal and external networks, with a link address set.
Ops for seats arrive as minors of major 1 when they are built.

## Change log

- Minor 15 adds optional `scope` to `network_init` for internal and external networks, with separate keys, stores and recovery files. `network_scope_set` also re-marks any non-personal network in the index.

- Minor 16 adds `rn1.` network codes with relay hints, optional `uses`, per-store daily code limits and founder-signed admitter changes through `network_admitter_add` and `network_admitter_remove`. Personal codes keep their format and single use.

- Minor 17 binds every room immutably to `local` or a member network at opening. `create_room` and `deliberation_convene` take optional `network`; existing-room ops and `list_rooms` take optional `networks`, defaulting to local-only visibility. Opted-in `list_rooms` entries add `network` and `scope`; every successful existing-room answer adds `room_network` and `room_scope`.

- Minor 18 adds leave and forget for non-personal networks. Leaving keeps their stores, keys and rooms and makes their rooms read only; forgetting deletes their rooms, index rows and files. Reads never expire a left network's time box in storage.

- Minor 19 adds founder relay registration and removal through `network_relay_add` and `network_relay_remove`, member relay listing through `network_relay_list`, optional `network.relays`, and `relay_told` on removal. Relay tokens are sent once over HTTPS and never stored or logged.

- Minor 20 adds signed canonical relay weights, weighted home and fallback computation, optional `weight` on `network_relay_add`, `network_relay_weight`, and explicit `network.relay_weights` in relay answers.

- Minor 21 adds `network_relay_known` and optional `known_relays` for relay marks on this computer. The relay gate refuses a network join code with an unmarked relay until the outside review passes. Only the outside review's own change flips the compile-time switch, recorded here and in `.ai/SECURITY.md`.

- Minor 22 lets `network_join` ask through an `rn1.` code's gated relays, answer `waiting: true` with a retained joining key, or store an internal membership after gating the signed record and start its network link.

- Minor 23 lets `network_computer_list` read a non-personal member or left network's own computers and `network_computer_accept` admit a waiting newcomer on a member network, send its introduction over that network's running link and answer with `delivered`.

- Minor 24 adds `network_work_together_set` and computes `network.work_together` from every accepted member's signed record over today's member list and this computer's internal scope mark. No app operations are carried on it yet.

- Minor 25 lets app messages arrive on an internal network that works together. Handlers learn the network and scope through `RADIO_NETWORK` and `RADIO_SCOPE`. A network that does not work together refuses app messages and computer records with app sections on its running link; `apply_computer` and `fetch` also refuse those sections. Files also arrive on an internal network that works together, into the app's own delivery folder, and each delivery names its network and scope. A network that does not work together refuses files with `not_together`.

- Minor 26 lets `send`, `message`, `keep` and `kept` take an optional `network` and use an internal network that works together; this computer refuses sending otherwise. Reading `kept` does not require work together. A `send` may also be refused with `that computer refused the file`.

- Minor 27 adds `network_direct_set` and optional `network.direct_port`, off by default and internal only. Each direct membership uses its own fixed UDP port on this computer's link addresses, plus its network's relays; scope-to-external and leave clear the mark.

- Minor 28 adds the shared mark: optional `shared` on `network_join` and `shared` on `network_list`, no own members or rooms on a shared computer, and rooms-only personal memberships. Its personal link has no app handlers or clients folder, so peers' app messages and files are refused; a later change at the same minor stopped storing and serving peers' sectioned computer records there. The mark is set before joining and stays if the join fails; a second personal membership is not added.

- Minor 29 adds personal-network room caches. A room's home pushes its messages and live status to accepted computers, which retain 30 days, expose cached rooms with `networks: true`, and refuse writes with `the room is homed on another computer`. The personal link uses minor 11 for the push and its cached-through answer.

- Minor 30 adds the member's outbox for posts into cached rooms with `networks: true`: `queued: true` and `post_id` on queueing, and `outbox` on reads until the home's numbered message arrives. Posts keep queue order and retry ids, wait at most 24 hours, and are bounded to 1,000 waiting per home. Other cached-room writes still refuse. The personal link minor stays 11.

- Minor 31 adds status sets and clears to the cached room's outbox with `networks: true`, answering `queued: true` and `post_id`. Reads include each entry's `kind`, status `key` and optional `expires_at`. The member checks cached ownership before queueing; the home rechecks ownership and caps, applies each retry once, and leaves no event for a clear that removes nothing. Link minor 12 carries the edits to the home. A home still on link minor 11 resets that request, so a status edit to it waits, and holds the posts queued behind it for that home, until the home upgrades or the edit's 24 hours pass.

- Minor 32 adds optional `port` to `network_join` for a shared computer's later personal memberships, each direct on its own fixed port with its own key, store and endpoint; listing and leaving cover these memberships. A later membership carries no rooms: its link answers `no_room` to room posts, pushes and status edits. Since minor 28 a shared computer's personal links neither store nor serve peers' sectioned computer records. A shared computer holds at most 8 later personal memberships, and an `rn1.` join refuses a later personal membership's id.

- Minor 33 lets a `register` member carry `network`, binding it to that network: Radio refuses its writes, turns and status lines in rooms of any other network and in local rooms with `the member is bound to another network`. `deliberation_result` adds `authors`, each seat labelled with its network. In `radio-client`, `Request::Register`'s `members` is now `Vec<RegisteredMember>` (with `From<Member>`), so a Rust app that builds the list from `Member` adds `.into()`. A new section, *Text from other networks*, says how an app treats text from another network's room.

- Minor 34 holds a member's writes for the person's review (*Posts held for review*): `post`, `status_set` and `deliberation_turn` by an unbound member into a room of an external network, or drafted (`drafted_from`) in a network that ranks above the room's, answer `held: true` and `held_id` and send nothing. `outbox_list`, `outbox_approve` and `outbox_decline` list, send and drop them; at most 100 wait per network. The three write ops take optional `drafted_from` and `leak_check`. In `radio-client`, `Request::Post`, `Request::StatusSet` and `Request::DeliberationTurn` gain those two fields, so a Rust app that builds them adds `drafted_from: None, leak_check: None`.

- Minor 35 holds room titles and convene questions too: a `create_room` whose new optional `author` is an unbound member, and a `deliberation_convene` by one, in a network this computer marks external, or drafted (`drafted_from`) in a network that ranks above the room's, answer `held: true` and `held_id` and open no room until `outbox_approve` opens it as this computer. Both ops take optional `drafted_from` and `leak_check`. `outbox_list` adds the kinds `room` and `convene`, and a convene's `convene` terms. In `radio-client`, `Request::CreateRoom` gains `author`, `drafted_from` and `leak_check`, and `Request::DeliberationConvene` gains `drafted_from` and `leak_check`, so a Rust app that builds them adds `None` for each; `HeldPost` gains `convene`.
- Minor 36 adds `about` and `log_read`, so a screen shows Radio's state, installation, apps and log without reading files.
- Minor 37 adds `time_box_ends` and `turns` to the deliberation view, so a screen shows the time left and groups turns by the round Radio counted them in.
- Minor 38 adds `name` to `about`, this computer's own name, and `members` to each of its `apps`, the number of members that app registered on this computer, so a screen names this computer and counts each app's members. In `radio-client`, `About` gains `name` and `AppUse` gains `members`, both `Option`, so a Rust app that builds either by hand adds `None`.
- Minor 39 adds `last_seen` to each `computer_list` and `network_computer_list` entry, this computer's own last live connection time in Unix seconds, current while connected, kept across restarts, and `null` when unknown or removed or left. The `computer` answers of `computer_accept`, `computer_block` and `computer_trust` carry the stored value. In `radio-client`, `Computer` gains `last_seen: Option<u64>`, so a Rust app that builds one by hand adds `None`.
- Minor 40 adds `room_invite` and a room's participants (§ *Rooms*): a room of an internal or external network takes posts over that network's link only from its participants. The network link takes those posts with no new link minor; a home before minor 40 resets them, as before. In `radio-client`, `Request::RoomInvite` is new and `Response` gains `participants`, an `Option`, so a Rust app that builds a `Response` by hand adds `None`.
- Link minor 14 needs no new socket minor: a member of a network asks the founder, then each admitter, for a newer network record when its network link starts and about every ten minutes after, and stores one only through the same check as a pushed record. An older computer resets the request, and the member asks the next one.
- Minor 41 makes `outbox_approve` and `outbox_decline` wait for the person's own confirmation: each answers `confirming: true` and changes nothing until the person confirms in Radio's own alert on this computer; Cancel, the timeout or a failed alert leave the write held (*Posts held for review*). New refusals: `this computer cannot show Radio's confirmation`, `that held post already waits for confirmation` and `too many steps wait for confirmation`. In `radio-client`, `Response` gains `confirming: Option<bool>`.
- Minor 42 adds optional `after` and `limit` to `computer_records`, so an app reads a network of any size in pages. A request with neither answers as before, and `too many records for one answer; ask for them in pages` once the records are past 8 MiB, which was an answer the client could not read. In `radio-client`, `Request::ComputerRecords` gains `after` and `limit`, so a Rust app that builds it adds `None` for each.
- Minor 43 makes `network_scope_set`, `network_work_together_set`, `network_direct_set`, and `network_relay_known` with a `url` wait for the person's own confirmation: each answers `confirming: true`, with no `network`, `delivered` or `known_relays`, and changes nothing until the person confirms in Radio's own alert (*Changing a mark*). An app that read the changed network from the answer reads `network_list` instead. A shared computer, and one that cannot show the alert, changes them with the `radio` command while Radio is stopped. New refusals: `that change already waits for confirmation` and `a shared computer's marks change only at its own command line`. No request or answer field is new.
- Minor 44 makes a `post` by a `human` author into a room of any network but the personal one wait for the person's own confirmation: it answers `confirming: true` and writes nothing until the person confirms in Radio's own alert on this computer; Cancel, the timeout or a failed alert drop it (*Posts held for review*). New refusal: `that post already waits for confirmation`. `room_invite` refuses a new participant while such a post waits. Room text, and what a handler's reply may not hold, now also count U+034F, U+17B4 to U+17B5, U+180B to U+180F, U+1BCA0 to U+1BCA3, U+FFF0 to U+FFF8 and U+E0080 to U+E0FFF as invisible characters. No shape changes in `radio-client`.
- Minor 45 adds `room_remove`: the home of an internal or external network's room takes a participant out of it, and `room_invite` lets it back in (§ *Rooms*). No link minor changes, and a participant's Radio needs no update. In `radio-client`, `Request::RoomRemove` is new.
- Minor 46 adds `rooms_full` to the networks of `network_list`: `true` while a network's rooms take all the space they may on this computer, absent otherwise (§ *Rooms*). New refusal: `that network's rooms are full on this computer`. In `radio-client`, `NetworkInfo` gains `rooms_full: Option<bool>`, so a Rust app that builds one by hand adds `None`.
- Minor 47 adds `network_rate`, with which a network's founder sets how often one participant may write into its rooms and any member reads it, optional `network.rate` in its answer, and optional `rate` in the signed network body, which an older Radio or relay refuses. A member now answers a pushed network record only once it holds one at least as new, and a room's home sends a participant such a record before its rooms; both use link minor 9's request. In `radio-client`, `NetworkInfo` gains `rate: Option<NetworkRate>`, so a Rust app that builds it adds `None`.
- Minor 48 adds optional `personal_only` to `delivery_folder_set`: an app takes files from the person's own computers only, so a computer of an internal network cannot fill its folder or take a name in it (§ *Files*, above). No link minor changes: the sender reads the refusal it already knows. In `radio-client`, `Request::DeliveryFolderSet` gains `personal_only`, an `Option`, so a Rust app that builds it adds `None`.
- Minor 49 adds `network_moderator_add` and `network_moderator_remove`, with which a network's founder names its moderators, and `network.moderators` in their answers. Nothing else reads the list yet: what a moderator signs is not built. The signed record has had the list since minor 15, so an older Radio from there on takes the new record. In `radio-client`, `Request::NetworkModeratorAdd` and `Request::NetworkModeratorRemove` are new and `NetworkInfo` gains `moderators`, so a Rust app that builds one by hand adds `None`.
- Minor 50 adds `network_moderate` and `network_moderate_undo`, with which a network's founder and moderators sign what they do, and optional `moderation` in their answers. In `radio-client`, `Request::NetworkModerate` and `Request::NetworkModerateUndo` are new, `ModerationAct` and `Moderation` with them, and `Response` gains `moderation`, so a Rust app that builds one by hand adds `None`.
- Minor 51 adds optional `hidden` and `note` to the messages of `read`, for a message a moderator hid (§ *Rooms*). An app that ignores both shows the text `A moderator hid this message.` by `Hidden`. New refusals: `this computer only has that message as hidden`, and `a moderator hid a turn of this deliberation` from `deliberation_result`. `status` leaves out the line a hidden message set. In `radio-client`, `Message` gains both, so a Rust app that builds one by hand adds `None` for each.
- Minor 52 adds the network state `removed`: this computer was removed from that network and its Radio has heard. New refusal: `this computer was removed from that network`, for what a left network refuses, `network_leave` and `network_code_revoke` aside, and for `network_join` with a code of that network. No link minor changes: the refused link's close carries the signed removal as its reason, which an older Radio ignores, so it goes on answering `member`. In `radio-client` nothing changes shape.
- Minor 53 adds optional `note` to the answer of `read`, beside `messages`: a sentence to show with the room when another participant's computer holds a different secret from its home (§ *Rooms*). In `radio-client`, `Response` gains `note`.
- Minor 54 adds `network_participant_block`, with which the person blocks a participant of an internal or external network on this computer only, and optional `blocked` in its answer. `read` and `status` leave out what a blocked participant wrote and set (§ *Rooms*). No link minor changes, since nothing of a block is ever sent. In `radio-client`, `Request::NetworkParticipantBlock` is new and `Response` gains `blocked`, so a Rust app that builds one by hand adds `None`.
- Minor 55 makes the person's other writes into any network but the personal one wait for their own confirmation, as minor 44 did a `post`: `status_set`, `status_clear`, `deliberation_turn` and `deliberation_convene` by a `human` author, and `create_room` with no `author` or a `human` one, answer `confirming: true` and write nothing until the person confirms in Radio's own alert on this computer (*Posts held for review*). An app that opened a room there and wrote into it at once now waits until `list_rooms` shows it. A computer that cannot show the alert refuses them (`this computer cannot show Radio's confirmation`), so there only a registered member writes into such a room or opens one. New refusal: `that write already waits for confirmation`. `room_invite` refuses a new participant while such a write into the room waits. No shape changes in `radio-client`.
- Minor 56 adds optional `network` to `post`, `status_set` and `status_clear`: the network the app expects the room in, `local` or an id. New refusal: `the room is in another network`, with nothing written, queued, held or asked (§ *Rooms*). In `radio-client`, `Request::Post`, `Request::StatusSet` and `Request::StatusClear` gain `network`, so a Rust app that builds one by hand adds `None`, or better the network.
- Minor 57 has `register` refuse a member of the kind `person` or `hidden` as it does `human`: `not a member kind`, with the whole list refused and the one before it kept (§ *Members*). An app that lists such a member has to leave it out before its list is taken again. No shape changes in `radio-client`.
- Minor 58 adds `network_name_set`, `network_vouch`, `network_vouch_remove` and `network_participant_list`: a computer signs the name it shows in an internal or external network, the founder or an admitter vouches for a participant's name or takes that back, and an app lists the participants with both. The list answers `network_participants`, the other three `network_participant`. What `read` and `status` answer does not change: they name no participant yet. In `radio-client`, `Request` gains one variant for each, `NetworkParticipant` and `Participant` are new, and `Response` gains `network_participant` and `network_participants`, so a Rust app that builds one by hand adds `None` for each.
- Minor 59 adds `network_left_list` and `network_left_delete`: an app lists what this computer keeps of networks that have no row any more, and asks the person to delete what one of them left (*Changing a mark*). A shared computer, and one that can't show Radio's alert, deletes it with `radio network left delete` while Radio is stopped. In `radio-client`, `Request` gains one variant for each, `LeftNetwork` is new, and `Response` gains `left_networks`, so a Rust app that builds one by hand adds `None`.
- Minor 60 says whose computer wrote each message and set each status line in a room of an internal or external network: `participant` in `read` and `status`, and `room_participants` beside `participants` in `room_invite` and `room_remove` (§ *Rooms*). A status edit of a line that another computer set is refused at once with `the status line belongs to someone else` where it used to be queued for the home to refuse. In `radio-client`, `Message` and `StatusLine` gain `participant` and `Response` gains `room_participants`, each an `Option`, so a Rust app that builds one by hand adds `None`.
- Minor 61 names a computer in an internal or external network by its key there, `m-` and 30 hexadecimal digits: in the `name` of `network_computer_list` and the ops that take one, in `home` and `author_host`, this computer's own included, and in `RADIO_FROM_NAME`. Until then those were the names the computers called themselves. An app that compared `home` or `author_host` with `about.name` to find this computer's own rooms or messages in such a network uses the `own` participant of `network_participant_list` instead; `local` and personal rooms are as before. Two computers may now ask to join under one name, so `the name is taken` no longer refuses a join there. No shape changes in `radio-client`.
- Minor 62 adds `quote_post`, with which the person brings messages of another network's room into a room of this computer, optional `reader` in `read`, and optional `quote` in its messages, whose `kind` is then `quote` (§ *Text from other networks*). An app that knows none of it shows a quote as one fixed sentence by the person, or, when assistants may read it, as the fenced text. A quote into a network's room is not built. In `radio-client`, `Request::QuotePost`, `Quote` and `QuotedMessage` are new, `Request::Read` gains `reader` and `Message` gains `quote`, each an `Option`, so a Rust app that builds one by hand adds `None`.
- Minor 63 adds optional `name` to `network_join`, the name the person shows in the network they ask to join, and optional `participant` to a computer in `network_computer_list`: who waits to be let in, by its fingerprint and that name. Show it to the person who lets the computer in, a name always beside the fingerprint and as unverified. In `radio-client`, `Request::NetworkJoin` gains `name` and `Computer` gains `participant`, each an `Option`, so a Rust app that builds one by hand adds `None`.
- Minor 64 adds `network_link_request`, `network_link_accept`, `network_link_decline`, `network_link_unlink` and `network_link_list`: the founders of two internal or two external networks link them, and each computer says whether the link counts by its own marks (§ *Links between networks*). Nothing is shared over a link yet, and none of the five asks the person in Radio's own alert. In `radio-client`, `NetworkLink` and `NetworkLinkAsk` are new and `Response` gains `network_links` and `network_link_asks`, each an `Option`, so a Rust app that builds one by hand adds `None`.
- Minor 65 adds optional `result` to `quote_post`, which brings in what a deliberation came to with each seat's last turn, and optional `result` to a quote (§ *Text from other networks*). An app that does not know it shows such a quote as those last turns alone. In `radio-client`, `QuotedResult` is new, `Request::QuotePost` gains `result`, a `bool`, and `Quote` gains `result`, an `Option`, so a Rust app that builds one by hand adds `false` or `None`.
- Minor 66 lets `quote_post` bring a quote into a room of the personal network or of an internal one, kept here or on another computer: the app names that room's network in the new optional `network`, and `a quote goes only into a room of this computer` is no refusal any more (§ *Text from other networks*). Into an internal network every quote waits for the person's confirmation. A quote on its way to a room's home is in `read`'s `outbox` with `kind: "quote"` and the fixed sentence as `body`, and one a moderator hid is no longer answered as a quote. In `radio-client`, `Request::QuotePost` gains `network`, an `Option`, so a Rust app that builds one by hand adds `None`.
- Minor 67 adds `network_link_mark`, with which the person marks a network this computer isn't in, for one exact `entry`, in Radio's own alert (§ *Links between networks*). With it a founder who isn't in the asking network can agree, and a link counts for a person who is in only one of the two. No field changes. In `radio-client`, `Request::NetworkLinkMark` is new.
- Minor 68 lets a room be shared with the network linked with its own: `create_room` and `deliberation_convene` take `shared_with`, `room_invite` takes a member of either network, and one bound to either writes there without being held (§ *Links between networks*). `list_rooms` entries and `held_posts` add `shared_with`, and existing-room answers `room_shared_with`. Nothing of such a room is sent to anyone yet. A Radio before this minor refuses a request with `shared_with` whole, so it never opens the room as one that isn't shared. In `radio-client`, `Request::CreateRoom`, `Request::DeliberationConvene`, `Room` and `HeldPost` gain `shared_with` and `Response` gains `room_shared_with`, each an `Option`, so a Rust app that builds one by hand adds `None`.
- Minor 69 lets the personal network link with an internal one: the six `network_link_` ops take its id as `network`, and `network_link_request` as `other` (§ *Links between networks*). In a list it counts as internal, so a link with a network marked external has `why_not: other_scope`. Radio's alert for `network_link_mark` says so. No room is shared with it yet: `create_room` and `deliberation_convene` refuse that with `the personal network shares no rooms yet`, where they said `the personal network can't be linked yet`. The members of the linked network are shown the personal network's name and its founder's key, which is that computer's own, until the two are unlinked, whatever a mark says later. No op or field is new, nor anything in `radio-client`.
- Minor 70 lets `room_invite` take any member of the linked network into a shared room, where before only its founder came in (§ *Links between networks*). Radio signs the card that shows it is a member there when this computer founded that network or admits to it, and else has it asked for. New refusal: `the linked network was asked to show that the computer is its member; invite it again in a minute`. Nothing of the room is sent to anyone yet. No op or field is new, nor anything in `radio-client`.
- Minor 71 has the person confirm a link and the scope of a first join, in Radio's own alert (*Changing a mark*). `network_link_request` and `network_link_accept` change nothing when asked and answer `confirming: true`, with no `network_links` or `network_link_asks`: read `network_link_list` for them. A network joined for the first time is `external` where it used to be `internal`, and `network_join` adds `confirming: true` when Radio asks whether it is internal; a shared computer's stay internal. None of its links counts until the person has said its scope (`no_mark`). Networks joined before keep their mark. An `rj1.` code for a network the person marked external with `network_link_mark` is refused with `that network was external here; it can't be a personal network`. New refusals: `say whether the network this computer joined is internal or external first` and, in Radio's log alone, `the networks changed while you were asked; ask again`. The question about a scope names the network's founder by fingerprint. No op or field is new, nor anything in `radio-client`.
- Minor 72 sends a room shared with a linked network to its participants (§ *Links between networks*), so `list_rooms` with `networks: true` can show one that another computer keeps. While the link doesn't count on a computer, writes into the room are refused there, those of the room's own network and of the person too, where only a member bound to the linked one was. New refusals: `the link between the room's two networks doesn't count here, so the room is read only` and `a room shared with a linked network takes nothing from other computers yet`. No op or field is new.
- Minor 73 lets everyone in a room shared with a linked network write there, from any computer that has it (§ *Links between networks*). `a room shared with a linked network takes nothing from other computers yet` is no refusal any more; while the link doesn't count on that computer the answer is `the link between the room's two networks doesn't count here, so the room is read only`. A write to a home older than this minor is refused for good. No op or field is new, nor anything in `radio-client`.
- Minor 74 holds what members write into a shared room while the link between its two networks doesn't count on that computer (§ *Posts held for review*): `post`, `status_set` and `deliberation_turn` answer `held: true` and `held_id` there, where they were refused, and what members had queued for such a room is held where it waited. `outbox_approve` of a write held for a shared room that is read only here is refused when asked, before any alert. The person's own writes, clears, steps and time boxes are refused as before. No op or field is new, nor anything in `radio-client`.
- Minor 75 says which of its two networks each computer in a shared room is from: `participant` gains `network`, in that room's answers and in a quote from it, and `quote` gains `shared_with` and `shared_with_name`. The quote's `scope` is the less trusted of the two, it goes only where a quote from either may, and in a room shared with a network this computer marks external, or has no mark of, a quote is answered as the fixed sentence. In `radio-client`, `Participant` and `Quote` gain these fields, so a Rust app that builds one by hand adds `None` for each.
- Minor 76 lets the founder and the moderators of the network a shared room belongs to hide messages and mute its members there (§ *Links between networks*). `a room shared with a linked network can't be moderated yet` is no refusal any more; two take its place, for the linked network's id and for muting one of its members. No op or field is new, nor anything in `radio-client`.
- Minor 77 lets a room be shared between the personal network and one it links with (§ *Links between networks*, *The personal network's*): `create_room` and `deliberation_convene` take either as `network` and the other as `shared_with`, and `the personal network shares no rooms yet` is no refusal any more. `room_invite` and `room_remove` take such a room, and still refuse the personal network's other rooms. Its `scope` and `room_scope` are `internal`, so an app that goes by `personal` to tell who reads a room goes on being right. No op or field is new, nor anything in `radio-client`.
- Minor 78 has a hide and a mute in a shared room count for the linked network's participants too, also for what they were already sent (§ *Links between networks*, which says what doesn't reach them). No op, field or refusal is new, nor anything in `radio-client`.
- Minor 79 shows, in a room shared with a linked network, the names of the other network's people on a computer that isn't in that network (§ *Links between networks*, *Who is from which*): `participant` there may have `name`, `vouched_by` and `duplicate_name` where it had the fingerprint alone, in that room's answers and in a quote from it. `vouched_by` is then a key of the network in `network`. No op or field is new, nor anything in `radio-client`.
- Minor 80 lets the founder and the moderators of the network a shared room belongs to mute somebody of the linked network there (§ *Links between networks*, *Hiding and muting*). `that computer is not a member of this network, and a linked network's can't be muted yet` is no refusal any more; `that computer is not a member of this network, nor in that room` takes its place, for a computer that never was in the room. No op or field is new, nor anything in `radio-client`.
- Minor 81 has a hide, a mute and their undo in a room of a linked network count on the person's own computers for what they were already sent, where that network shares the room with the personal one (§ *Links between networks*, *The personal network's*). The `note` that computers of a room were given different secrets can now come with such a room, or with one of the personal network that is shared. No op, field or refusal is new, nor anything in `radio-client`.
- Minor 82 adds optional `shared` to the computers of `computer_list`, and of `network_computer_list` for the personal network: `true` for one that says it is a shared computer (minor 28), absent for one that says nothing. A shared computer signs that into its own record, as a role of Radio's own, when it joins a personal network, and hands it to the computer that let it in; the others get it in their catch-up (link minor 15) or their join answer. One that joined with an older Radio signs it when its updated Radio starts, and all of them get it in their catch-up. No link minor is new: an older Radio keeps and passes on the record, and shows the role in `computer_records`. New refusal: `that role is Radio's own`, for a `resign` that names it. In `radio-client`, `Computer` gains `shared: Option<bool>`, so a Rust app that builds one by hand adds `None`.
- Minor 83 has the person confirm a new name of this computer's in a network, leaving one and deleting one it left (*Changing a mark*): `network_name_set`, `network_leave` and `network_forget` answer `confirming: true` and change nothing until then, as `leave` does where Radio can ask. An older Radio does each when asked, so an app that relies on the alert checks the minor. New refusals: `a shared computer changes that only at its own command line`, and, in Radio's log and at the command line, `what you were asked about has changed; ask again`. No op or field is new, nor anything in `radio-client`.
- Minor 84 has the person confirm who comes into a room, and says who is in one. `room_invite` lets nobody in when asked: it answers `confirming: true`, without `participants`, until the person confirms in Radio's own alert on this computer (*Posts held for review*). **An app that invites by itself now waits for the person's yes:** it goes on when `room_participant_list` names the computer. **A computer that can't show the alert, today every one but a Mac, lets nobody into a room** (`this computer cannot show Radio's confirmation`). `room_invite` takes several computers at once in the new optional `computers`, in place of `computer`; an older Radio refuses such a request whole. `room_participant_list` is new. New refusals: `an invitation names 1 to 20 computers`, `an invitation into that room already waits for confirmation` and, in Radio's log alone, `what you were asked about has changed; ask again`. In `radio-client`, `Request::RoomInvite`'s `computer` is now an `Option` and `computers` is new beside it, so a Rust app that builds one writes `Some` and `None`; `Request::RoomParticipantList` is new.
- Minor 85 adds optional `admits` to the networks of `network_list`: whether this computer lets others into that internal or external network. `network_computer_block` takes a computer that waits to join such a network, which answered `no such network` before, `network_computer_accept` lets one refused so in after all, and `network_computer_list` gives a refused one its `participant` too. No link minor is new: an older Radio's ask to join hears the refusal like any other. In `radio-client`, `NetworkInfo` gains `admits: Option<bool>`, so a Rust app that builds one by hand adds `None`.
- Keeping a forgotten network's external mark needs no new minor: `network_forget` keeps the id of a network that was marked external, so `network_join` brings it back `external` where it used to come back `internal`, and an `rj1.` code naming that id is refused with `that network was external here; it can't be a personal network`. No op or field is new (*Changing a mark*).
- Keeping a left personal network's keys needs no new minor either: `join` and `network_join` refuse a code for another network under its id, where they used to join it and show it the rooms kept here. The refusals are new phrases; no op or field is (*Changing a mark*).
- Link minor 15 needs no new socket minor: about once a minute a computer of the personal network compares what it holds with one other accepted computer and pulls the signed introductions, removals and computer records it lacks, applied under the same checks as before. An older computer resets the request, and the round is skipped.
- Link minor 16 needs no new socket minor: the computers of a network pass on the signed records of its moderators, and one that was off reads the ones it lacks from the founder, or from a moderator or an admitter when the founder can't be asked. Minor 50's ops sign them. All three have their effects (`network_moderate`). It also sends a room's participants the room's secret, from its home, which the records' hashes include, and with it which of the participants the home took out of the room. When a hide is undone, the home also sends the message, once, to each participant that only got the stand-in. The participants' computers also compare that secret with each other, by a proof that doesn't show it (minor 53). An older computer resets all these requests, so it holds no record and no secret, and keeps a stand-in, until it upgrades; its rooms go on arriving, a muted participant's messages among them, and a message hidden before it was sent arrives as the text `A moderator hid this message.`
- Link minor 17 needs no new socket minor: a computer of a network hands the display name it signed, and the vouches it signed, to the members it can reach, and one that was off reads the ones it lacks from the founder, or from two admitters or moderators when the founder can't be asked. Minor 58's ops sign and show them. An older computer is sent none of these requests. A network's founder can also be asked to link it with another one, and its computers pass on the records of the networks it links with; minor 64's ops ask, and Radio passes the records on by itself. An older computer resets those requests.
- Link minor 18 comes with minor 60: a room's home says in its pushes, over an internal or external network's link, which participant set each status line, once the computer it sends to has been sent that participant. A computer with an older Radio is sent the lines without, as before, and shows no `participant` with them until both are updated and the room has something new.
- Link minor 19 comes with minor 63: a request to join an internal or external network may carry the display name the joining computer signed for it. An older computer refuses one that does, so a refused request is sent once more without the name: the person there sees the fingerprint alone, and the name follows from the joining computer once it is in.
- Link minor 20 comes with minor 66: a room post, a message in a room push and a lifted message may carry a quote. A computer whose hello says an older minor is sent the message without it, so its people see that there is a quote and not what it says, and a room whose home is older keeps no more than that either. Once updated they get the quotes brought in from then on; one that arrived without is brought in again by hand.
- Link minor 22 needs no new socket minor: a changed record of the personal network reaches the person's other computers, from its founder or from any of them that has it, in the first catch-up round (about one a minute, each with one of the others) that asks one that has it. A computer that joins may answer `join` and `network_join` with an older `version` of the record than its inviter has, and hears the newest one in its first catch-up rounds: the inviter gives it the newest one that names no link with another network, because a Radio up to v0.4.0 joins with no other.
- Link minor 23 comes with minor 69: the personal link carries asks to link and the records of the networks the personal one links with, which each catch-up round compares with the other computer's. A shared computer of the person's asks for none of it and resets those requests (N8), so its `network_link_list` shows a link of the personal network as not `agreed`, though it may be. An older computer resets them too: a founder's with an older Radio hears of no ask, so `delivered` stays absent, and any other holds no record of the linked network until its Radio is updated.
- Link minor 24 needs no new socket minor: the ask for a newer network record says the epoch of the one held, and the answer brings the record the recovery key signed too, for a computer that missed it. In a network other than the personal one each round also asks one other member at random. No op signs a recovery yet. An older computer is asked without the epoch, compares versions alone, and refuses a recovery that differs from the record it holds in more than the founder and the release key.
- Link minor 25 comes with minor 72: a room push over an internal or external network's link may name the other network of a shared room, whether the room belongs to that one, and which of those named are members of neither any more. An older computer would refuse such a push, so it is sent nothing of a shared room, and gets the room once its Radio is updated.
- Link minor 26 comes with minor 77: the personal link takes a room push that names the other network of a shared room, with its participants, and the asks for member cards and the cards themselves, as the links of other networks do. A shared computer of the person's resets the two about cards and refuses such a push. An older computer resets all three, so it is sent and asked none of them, and gets the room once its Radio is updated.
- Link minor 28 comes with minor 79: a computer that sends a shared room hands its participants, over the link that room goes over, the personal one included, the names that the other network's people in it signed and the vouches for them. An older computer is sent the room without them. A shared computer of the person's resets them on its personal links.
- Link minor 29 comes with minor 80: the signed mutes of a linked network's members go to the members of a shared room's network, and from the room's home to the linked network's participants, with a hash in place of the key. An older computer is sent none of them, live or when it catches up, and gets the ones it lacks after it upgrades.
- Link minor 30 comes with minor 81: the personal link takes a room's secret with the list of who was taken out, a message in place of its stand-in, the hides and mutes a shared room's home hands over, and the comparing of secrets, as the links of other networks do, for a room shared with a linked network and for no other. A shared computer of the person's resets all four. So does an older computer, which is therefore sent none of them, and gets them once its Radio is updated.
