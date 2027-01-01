# Decisions: radio

The decisions this repo was founded on (2026-11-10). Newer decisions go above them.

## 2026-12-31: D97. Refusing a computer that waits is this computer's own answer

Somebody who asks to join an internal or external network waits at the computer whose code they used. The person there could let
them in or do nothing. The nearest thing to a no was a moderator's removal, which shuts the key out of the whole network, for good and in
front of everyone, over somebody who was never in it.

- **`network_computer_block` says no, on this computer only** (protocol minor 85). The op was already there and already meant that in the personal network. In another
  network it takes a computer that waits here and nothing else, so it can't be mistaken for putting a member out. No record is signed and no member is told, so any computer
  somebody asked at may say no, an admitter's or not; only the founder that the newest record there names can't be refused, since this computer would then drop the removals they sign. The one who asked does hear it: their next ask ends with `the join was refused`, where silence kept their screen asking every 15 minutes for as long as it stood open.
- **It can be taken back.** The ask is kept, so accepting it later works, under the name it came with. Another admitter whose code the same person uses may still let them in, and this computer then takes
  that introduction as it takes any other: else its list of members would differ from everyone else's, and *Work together* and the relay's history go by that list. Who must stay out is removed by a moderator, as before.
- **A refused one stays listed, and flags nobody who waits.** The usual reason to refuse is somebody under a name that isn't theirs. When the real one then asks, a flag that their name reads as another's would point at the wrong person.
  So one that waits is compared with the members and with the others that wait; a refused one is compared with all of them.
- **`network_list` says whether this computer lets others in** (`admits`). A code from a computer that may not brings its bearer to a door nobody there can open, and nothing told an app so. It is worked out from the newest record here, like
  the check that decides, which stays where it was. An app must not read an absent `admits` as no: an older Radio says nothing.

No link minor and no store version. **Not a request that expires**: a no that runs out by itself would let the same person ask again and again, and each code already runs out.

## 2026-12-31: D96. The person says who comes into a room

An app could let any accepted member of a network into a room of it, with no word from the person, and the newcomer was sent the last thirty days (`SECURITY.md`, N15's gap).

- **Radio asks, in its own alert, before anybody is in.** What a newcomer has read can't be taken back, so this belongs with the writes a person confirms. Every app waits for it, those that invited by themselves too, and a computer that can't show the alert lets nobody in. If there were a way around the alert, any app could take it.
- **One alert for everybody asked for at once, at most 20.** Three alerts for three people teach the person to press through them. Twenty lines can each be read, with the fingerprint beside the name, and each says whether another computer of the room's networks goes by that name, in the room or not: the one the person has in mind may not be in yet. All come in or nobody does, so the yes is for what the alert said.
- **The yes is for what was shown.** Radio puts the same alert together again when the person presses Invite, and refuses when it would say anything else: another name, a vouch taken back, a new scope.
- **A write that waits keeps newcomers out, and an invitation that waits stops no write.** A write asked for first was confirmed for those in the room then (N12). One asked for later is shown after the invitation, so the person knows who reads it.
- **Taking somebody out asks nothing.** It takes reading away, and may be urgent.
- **Who is in a room is a question of its own.** An app used to learn it from the answer to an invitation. Now that this answers before anybody is in, `room_participant_list` says it, also on a computer that has a copy, which knows it from the room's home.

## 2026-12-31: D95. The person says yes to a name, a leave and a delete in a network

`network_name_set`, `network_leave` and `network_forget` acted when they were asked. So any program of the same user, or a script in the page of an app that shows
the screen, could send everyone in a network 64 bytes at a time, take this computer out of a network, or delete a left one's rooms and keys for good.

- **All three wait for Radio's own alert, in every network they work in** (N15, protocol minor 83), as a mark does, and `confirming: true` takes the place of the answer. A marked scope makes no difference: a delete is as final in an internal network.
- **No rate limit in place of the alert for a name.** Any limit that lets a person rename at all still lets 64 bytes of the caller's choice out each time, with nobody asked.
- **Where no alert can be shown, the socket refuses, and the stopped Radio's command line asks,** as for a mark. So leaving stays possible there. On a shared computer it is the same, as nobody sits at it.
- **The `radio` commands are no way around it.** While Radio runs they go over the socket, where nothing tells a terminal from any other program, so they wait for the alert too.
- **Leaving the personal network asks on every Mac that isn't a shared computer, by `leave` as by `network_leave`, and elsewhere goes at once.** The other computers have to be told, or they go on trusting this one, and only a running Radio tells them. So the stopped Radio's prompt can't take that step, and refusing it would leave no way out. It only takes away. A Mac that nobody sits at is removed from another of the person's computers. The gaps are in `SECURITY.md`.
- **A yes is to what was read.** The question is made again before the step is taken, and a different one is refused. So a yes to a delete doesn't cover rooms that came since.
- **The screen's own second question goes.** Radio's alert says more than it did, and two questions in a row teach a person to press through both. The screen sends none of the three to a Radio below minor 83, which would do it at once.

## 2026-12-31: D94. A shared computer says so in its own record

The person's other computers couldn't tell which of them is a shared one, with nobody at it, so a list showed it like any other. Only
that computer knows its mark, so it has to say so, and to computers that are off when it joins too.

- **It goes in the record each computer signs of itself (D20)**, as one role, `radio-shared-computer`. The catch-up and the join answer already carry that record, so there is no new request, no link minor and no store version, and a Radio that doesn't know the role keeps the record and passes it on. A new field in the record would have been refused whole by every older Radio, addresses and all. The hello says it to one computer at a time, and only while both are on.
- **Radio signs it, not an app.** A shared computer takes no `resign`, so before this it had no record. It signs one when it joins a personal network and hands it to the computer that let it in; the others get it in their catch-up. One that joined with an older Radio signs it when its updated Radio starts, for the catch-up alone. The record has no addresses, since the join gave those. It is signed once, and again only under a new name of the computer's, so that one signed under a name the others don't know doesn't stay the last. `resign` refuses the role on any other computer, and drops one an older Radio let an app set, so roles still mean nothing to Radio but for this one (amends D20).
- **It is a hint, never a control.** The signature says whose word it is, not that it is true: one of the person's own computers can claim it falsely or leave it out, and gets or loses a badge. No check reads it. What a shared computer may not do is settled on that computer, by its own mark (N8). So a home still sends a room that was shared with a linked network to a shared computer somebody invites.
- **Only an accepted computer is marked.** One that waits, or that the person blocked, gets nothing next to its name by its own word while they decide.
- **Silence stays silence.** `shared` is `true` or absent, never `false`, because an older Radio says nothing.
- **Personal networks only.** The owner of each personal network a shared computer is in sees the mark there. The members of other networks are not told.

## 2026-12-30: D93. The two sides of a shared room don't compare its secret

Participants of a room compare its secret (D50), each over its own network's link. In a room shared with a linked network each side therefore compares only
within itself, and no comparison shows when the home gave the linked side a secret that wasn't made from the room's own (D87).

- **A computer in both networks doesn't compare across.** It has a key in each, and the other side knows it by the one that was invited. To be answered there it would have to show that both keys are its own, which anyone it asks could pass on, and which can't be taken back. Separate keys are there to prevent that (N2, D81). So the gap is written down in `SECURITY.md`, and `CONTRACT.md` says what a `read` without the sentence means in such a room.
- **Signed posts can close it.** When a post is signed by its author (N12, not built), it can carry, under the signature, a hash of the linked side's secret, which both sides can have. The first one by somebody other than the home that is passed on from the other side then shows a difference, and no key but its author's.
- **It doesn't settle the home's own key.** Whether the home may show it, so that what it hides or mutes reaches the linked side (D89), is still open.

## 2026-12-30: D92. The personal link carries what a hide and its undo need in a shared room

A room shared between the personal network and a linked one went over the personal link without its secret, who was taken out, lifted
messages, the linked network's records and the comparing of copies (D88). So a computer of the person's that was sent a stand-in kept it
after the hide was undone, and one that had the message before a hide went on showing it.

- **All of it goes, by the rules of a network's link** (D50, D87, D89). This takes back D88's "no secret, no list, no lifted message, no comparing". The home sends the linked side its own secret, hands over the hides and mutes that somebody in the room signed, and sends the message once a hide is undone. The computer of the person's checks them as a linked network's member does.
- **Only for a room that is shared.** The receiver looks at its copy, not at the message: a room it doesn't hold as shared with a linked network is answered as one that isn't here. The person's own rooms have no participants and need no secret, and a computer of the person's can't give them one.
- **A shared computer resets all four** (N8), as it does the requests about cards and names. It holds no such room.
- **The person's own rooms go first.** What follows them stops at 10 seconds for each kind, or when the request it is in then ends, and a computer that doesn't take it waits with that alone. A computer that has no connection isn't dialed for the secret, the records or a lifted message, which on a network's link is worth a dial; it gets them once something connects the two. Copies are compared on a thread of their own, which dials as on a network's link. So a computer of the person's that is off holds up nothing for the others.
- **What the home's own key signed still isn't handed over** (D89). The person's computers know that computer, yet the record would show them its key in the other network, which the home tells nobody on this side. One rule for every link is easier to keep than one with an exception for the person.
- **An older Radio is sent none of it,** by the link minor its hello says, since it would reset the connection's request each time.

## 2026-12-30: D91. A mute of the linked network's member names them by a hash

Nobody could mute a member of the linked network in a shared room (D87). A mute names its subject by key and goes to every member of the
room's network, most of whom aren't in the room and know nothing of that person.

- **The record has a hash of the key,** made with the secret that both sides of the room have and with the name that records give the room (`Act::MuteLinked`, link minor 29). Both sides can work it out for whoever is or was in the room. The room's network's other members have neither the secret nor the key. They see that somebody of the linked network was muted, in a room they can't name.
- **It is an act of its own,** not a mute with another kind of subject. A key and a hash are both 64 hex characters, so a mute that could hold either would let a signer pass one off as the other. In the store its target has a prefix that no key has.
- **It counts against whom a mute by key would** (D38, D43): never against the founder, and against a moderator only when the founder signed it. A signer can write the hash of any key, and nobody outside the room could tell. So the store keeps such a mute as it came, and whoever is in the room looks for whom it fits among all who ever were there and asks the rule then. It isn't kept to people who are strangers to the room's network: somebody muted so may join that network later, and whoever let them in, an admitter, would have lifted a moderator's mute.
- **A mute is signed by key when this computer knows the key as one of the room's network,** and by hash otherwise. So both may stand against one person, and an undo lifts both.
- **The room's home hands it over as any other mute** (D89), when it fits somebody in the room other than the home, whose key in the room's network the hash would let the linked side find (D81). The receiver works out whom, and keeps the mute by key beside its copy. One that fits nobody there yet is answered as not kept, and comes again.
- **Only somebody who is or was in the room can be muted so.** For anybody else the moderator would sign a hash that nobody could ever match, so the op is refused.
- **An older Radio is sent none,** since a page or a message with an act it can't read is refused whole. It says that it reads them when it asks for the records, and a member that catches up after an upgrade reads the list from the start, and goes on to the next moderator when the founder that answered is an older one. Until then an older home goes on taking the muted one's writes, and the network's other computers in the room leave them out.
- **What the home's own person signs still stays with this network** (D89): the linked side isn't handed that mute, as it would show them the home's key. The home refuses the muted one's writes all the same, so what is missing there is only what was written between the mute and its arrival at the home.

## 2026-12-30: D90. A shared room's home hands on the names the other network's people signed

In a room shared with a linked network, a computer in only one of the two had a fingerprint and no name for everybody of the other (D86).
Its cards say who is a member there, and nothing of what they are called.

- **The signed records themselves, never the home's word.** A name is taken with its owner's signature for its own network, and a vouch with its signer's. The home can keep one back or send an old one first; it can't make one up.
- **They count as cards do** (D72). They are kept under the link's entry, only of whoever a card that counts shows or of the founder, and a vouch counts while the newest record held of that network names its signer as the founder or an admitter. All of it is asked at each read, so a role that ended or a card that ran out needs nothing cleaned up.
- **They go with the cards, ahead of the push that names their owner,** and only of those the cards show and the other network's founder. Whoever is in both networks under one key is in the room as a member of the one it goes to, and that network isn't told what they are called in the other.
- **They go again once the network's record is another one.** A participant drops them when the link ends, and a name signed before is the same after the two networks link again, so its signature alone would say that it is still held there.
- **A room never waits for a name.** It does wait for a card, since without one nobody could say that an author is of either network. A name is only what to call them. One that isn't taken is tried again later, and the room goes without it.
- **A vouch for a former name isn't handed over.** It counts for nothing, and would tell the other network what somebody was called before. A vouch taken back is, so that the other side stops showing it.
- **A name of somebody no card shows is answered as one that is kept.** Anybody of this network may hand records over. An answer that told the two apart would say which keys of the other network have a card here, which is who is in the rooms the two share.
- **A computer in both networks asks its own store alone.** That one hears of a change at once and from every member; what the home handed over is as old as its last push.
- **Over the personal link too,** for a room shared with the personal network (D88): a computer of the person's that isn't in the linked network is one of the two kinds this is for. A shared computer takes none. Nothing goes the other way, since the personal network's computers sign no name.
- **Whose vouch it is stays a key.** It is the other network's founder's or an admitter's, whom this computer may know nothing else about, so an app says which network the key is of. The network's own members have the same key and can compare.

## 2026-12-30: D89. The linked network's members are handed a shared room's hides and mutes

The home of a shared room sent the linked network's members a stand-in for what was hidden (D87), but who had the message before the hide went
on seeing it. They hold none of the room's network's records, and nobody there may hand them all.

- **The home hands over the hides and mutes of that room, as they were signed,** to each participant from the linked network once it holds the room and its secret and was shown everyone in it (`Request::SharedModeration`, link minor 27). Each names the room as its own network does, so the name comes with them and isn't sent apart.
- **The receiver checks them itself.** The signature; that the record is of the network the room is shared with; that all of a room's have one name; and that the signer is the founder or a moderator in the newest record it holds of that network, which it has as a member of a linked one. The home's word is not enough for who moderates there.
- **Never what the home's own key in the other network signed.** The home hands over only what somebody in the room signed, and the linked side sees everyone in it but that key. So a signer they can't find there is the home, and its signature would tell them the key they are not told (D81). The home keeps such a hide or mute back, and a mute of that key too. That leaves a real hole: the person who opened a room is often its founder, and what they hide stays with whoever was already sent it, until another moderator in the room hides it as well. Showing the key can't be taken back, so it waits for a decision on whether a computer in both networks may show that its two keys are one.
- **An undo is the home's word, with no name.** Handing over the signed undo would show the home's key again, and leaving out the home's undos would keep a message hidden for good that everybody else sees. The word gives the home nothing new: it decides already what of a hide the linked side gets, and could send the text as a new message.
- **Who moderates now counts when a record arrives.** One that was taken stays when its signer loses the role, as in the room's network. One that comes later isn't taken, and the home doesn't send it: the receiver has only the newest record and can't tell when somebody had the role. The home starts again from the first record when who moderates or who is in the room changes, so what was held back goes once it can be checked.
- **A mute has no effect on the founder, nor on a moderator unless the founder signed it,** as in the room's network, by the record held at the time of reading. Once the link ended and the record is gone all of them count: more is left out, never less.
- **They are kept beside the copy, in `rooms.db`** (version 28), and go with it, not when the link ends: the copy stays readable then, and what was hidden stays hidden. At most 1,000 hides and 1,000 mutes by one signer, and 20,000 in all, for the rooms of one home. Counted by home, because the receiver can't tell whether a record is of the room it is handed over for: a home could hand the same ones over for room after room, and use up a moderator's places in everybody else's. What is past that is left out. There is no bound over all homes together, each of which is a member that somebody let in.
- **An older Radio is sent none.** It goes on as before.

## 2026-12-30: D88. A room of the personal network and a linked one goes to the computers invited, and counts as internal

The personal network linked (D75) and shared no room: its link would have pushed one to every computer of the person's as an ordinary
room, and nobody signed cards for those computers.

- **Such a room is another network's room that the personal link carries.** What a network's link does with a shared room (D77, D81, D83, D85, D86, D87) does the same over the personal one: participants, cards first, each side's marks, each write checked at the home. So there is one set of rules. The person's own rooms go as they went, to every computer, without participants.
- **Only the computers invited get it.** The person's other computers could be trusted with it, but the linked network's members see who is in the room and can't see the rest. A room that goes where nobody was told is what N1 rules out.
- **It counts as internal, everywhere the scope is asked.** People other than the person read it. So the person confirms their own writes (N15), a draft from the personal network is held (N4), a quote goes out of it only into the person's own rooms (N6), and this computer goes by its key there (N12). An app is told `internal` too: one that shows `personal` as "only you" would be wrong. `network` still says which network it is.
- **The personal network's founder signs the cards for its computers.** That narrows D75's "nobody signs who they are": it is the network's founder, as in any network, and the personal network has no admitters. While that computer is off, no other of the person's can be shown for the first time. Any of the others could sign as well, since they are one person's, but the linked network could check none of them against the record it has.
- **No secret, no list of who was taken out, no lifted message, no comparing of copies.** They serve hides and mutes. The home applies those of a linked network's room (D87) to what it sends over the personal link too, and that needs none of them. The personal network has no moderators, so nobody hides or mutes in a room of its own. The personal link resets the four as before; carrying them is a later step (done in D92).
- **One round for both kinds of room.** The worker of the personal link takes a computer's rooms in one order by id, ordinary and shared, so a computer that is off has one backoff and a room that is refused is passed over like any other. Between other people's computers `room_store` holds back everything for that one, as a rate and a full store concern all of a network's rooms. Here they concern the shared room alone, so on the personal link it holds back that room alone, in what is sent and in what waits to be sent home.
- **An ordinary room has no rate, and doesn't use up a shared one's.** The count toward the personal network's rate takes the shared rooms alone. Else a busy evening of the person's own agents would keep them from writing to others.
- **A shared computer keeps and shows nothing of it** (N8). The others don't know which of them is one, so it can be invited, and may be sent the room; its Radio refuses it and takes the rest.
- **The linked network sees the `node.key` of each computer invited.** A push names who is in the room by the key each has in its network, and in the personal network that is the computer's own. D75 showed the founder's alone. A key only for such rooms would be another identity to sign, to show and to lose; the endpoint behind this one lets in only computers the person accepted.

## 2026-12-30: D87. A shared room is moderated by the network it belongs to

A room shared with a linked network could be moderated by nobody. Its two sides keep it under different networks and know its home by
different keys, a record goes to every member of the network it is signed in, and a mute names its subject by key.

- **The founder and the moderators of the room's own network, over everyone's messages.** The person who opened the room chose that network, and its founder sets the rules there. The linked network's have no say, also in the copies of its own members: a record signed there for such a room counts for nothing.
- **The home applies the records for both sides.** It holds them as a member of the room's network. Before it sends a message or a status line over the linked network's link, or takes a write there, it asks those records, not that network's. When it can't read them the room waits, so a fault there never sends what may be hidden.
- **A message's hash has the room's name in place of the home's key,** as the home and as the author of what the home wrote. The two networks know that key differently and neither is told the other (D81), so with a key in it only one side could ever check a hide. Rooms that aren't shared are hashed as before. No release signs a record yet, so none changes.
- **The room's own name stays as it was,** with the home's key in it. Without that, somebody dishonest in the room could open another with the same secret and id, and have a moderator sign there what counts in the first.
- **The linked side's participants get another secret, made from the room's own.** With the same one, somebody there could put each key of the room's network into the name until it matched a record, and so learn which of them the home has there. Now the name needs a secret that only the room's own network's participants have. A message's hash is made with the linked side's, which both can have. The home will hand the linked side the name itself with the records, and it proves nothing there. Members of one network still compare their secret with each other (D50), as theirs is the same.
- **Nobody mutes a member of the linked network yet.** The record would show their key to every member of the room's network, most of whom are not in the room. A mute that names its subject by a hash that only the room's participants can work out is a later step, and so is handing the records to the linked side. Until then the linked network's members keep what they were sent before a hide.
- **A lifted message that is answered `no_room` holds back only that room's.** A participant whose marks don't count the link answers so, and the lifted messages of its other rooms waited for minutes behind it.

## 2026-12-30: D86. A shared room says which of its two networks everyone is from

Everyone in a shared room writes there (D83), and an answer about it showed whoever is of the other network as a former member of this
one: a fingerprint and nothing more. A quote from it named the room's own network alone, as if all of them were from there.

- **What this computer knows itself decides, never the home's word.** A push names who is in the room and what the other network is, not who is from which. This computer's own lists of members say it, and for a network it isn't in the cards (D72) do. The home could tell it more often, and it could lie.
- **Nobody is guessed.** Whoever none of these shows is of no `network` in the answer. "Not in ours, so in theirs" would be right most of the time, and wrong for a member this computer hasn't heard of yet: it would show one of the private network's own as somebody from outside.
- **A former member keeps its network, where nothing says more.** What it wrote it wrote as a member there. But a moderator can remove a key that never was the network's member, as a way to keep it out, so a network it is a member of now comes first, and whom both removed is said to be of neither.
- **Cards count for this only while the link counts here,** as for everything else. This computer's own lists need no link.
- **A name comes from the network its owner signed it for,** so a computer in both networks shows everybody's. One in a single network has no name for the other's people yet; the home will have to hand those on, signed.
- **Names are compared across the two among the room's own people.** Within a network the flag compares all its members. Across both it would flag everybody who is in the two networks under one name, with nobody else in the room by it.
- **A shared room is as trusted as the less trusted of the two,** for what leaves it. While the link counts both marks are the same. Once they differ, what is quoted says the lower one, and goes only where a quote from either may, so an internal network's messages don't reach another internal one because the room's other network is external. One that this computer has no mark of counts as unknown.
- **A quote in a shared room is shown while this computer marks both internal.** Members of either bring quotes in there, and a quote in an external network's room could be anyone's words made up (D70). For a network this computer isn't in, the mark the person made counts, whichever founder they made it for: it says what they take the network for, not whether a link counts.
- **No link minor.** Nothing new goes over a link. An older Radio that is sent a quote with the new labels shows it without them. The quote has the names of the other network's people now, so that Radio puts them, and who vouches for them, down to the room's own network; until now they had none. No release can share a room yet.

## 2026-12-30: D85. What members write into a shared room whose link stopped is held

A shared room was read only on a computer where the link didn't count (D81), and what members wrote there was refused or, once queued, waited for
its 24 hours (D83). SECURITY N7 has it held, as N4 holds any other.

- **A member's post, status line and turn is held** while the link doesn't count here. Refusing lost the text, and the member's app could only try again. Held, it is where the person can see it, and it goes when they let it, once the link counts again.
- **What waits in the outbox is held too,** by the worker that would send it, on its next step. It asks this computer's marks and stores each time, so nothing has to notice the moment a link ends: a founder's record and a changed mark look the same to it. That replaces D83's "waits, and isn't held": a write that goes by itself up to a day after the link came back may no longer be what its member would say.
- **Everyone's, also of a member bound to one of the two networks.** That binding lets them write unheld because the link makes the two networks one audience (N5). Without it nothing says who will read the room when it opens again. So D74's "refused, not held" for a member bound to the linked network ends here. Whoever may not write there while the link counts is still refused.
- **The person's own writes are refused, or wait.** They are never held (N4): the person would be asked to review themselves. One they confirmed before the link stopped waits for up to 24 hours, as before.
- **Clears, steps and time boxes are refused.** They carry nothing to review, and a clear is never held anywhere. One a member had queued waits for up to 24 hours while the room shows its line, and goes by itself once the link counts again; the rest are dropped.
- **Only a link that is known not to count holds anything.** Where a store can't be read a new write is refused and a queued one waits, so a busy file doesn't fill the person's list.
- **Nothing held goes by itself when the link counts again.** A held write needs the person's word (N4, N15), and an approval is refused before the alert while the room is read only. As with any held write, nobody new can be invited into the room until the person has approved or declined them all.
- **A time box isn't stopped.** The record of a deliberation in a read only room stays as it is, as in a network that was left. Its time goes by all the same, and it ends when the room can be written again.

## 2026-12-30: D84. What was kept since a recovery goes first once a relay takes the recovery

A full relay that carries neither the new founder's computer nor the replaced one's refuses a recovery until a place comes free (D80). It is
sent the removals meanwhile, and refuses the new founder's own, since it doesn't carry who signed them. They then counted as refused and waited
their turn (D82), behind as many records as whoever stole the replaced founder's key chose to sign: over an hour behind 4,096, and days behind
tens of thousands. All that time the relay went on carrying a computer the new founder had removed.

- **What this computer kept since the recovery counts as not answered yet once the relay takes it,** so it goes first, at once and in the order it was kept. That is everything kept under the new epoch, whoever signed it, since the relay judged all of it by the replaced founder's record. What it refuses then takes turns again.
- **After two recoveries that the relay missed, only this founder's own records from between them go first too.** A founder in between may be a thief, whose thousands would go ahead of the new founder's removals. What an admitter signed between the two waits its turn too, since an admitter can sign thousands as well. If the founder signs a newer network record before the relay has answered about their own from between the two, that record waits for the answers, as it does for what was kept before a recovery (D80).
- **Once for each recovery.** Radio keeps the epoch of the record each relay took last (`fleet.db` version 42), so a relay that takes each newer record isn't sent everything again each time. A relay the store has no epoch for, as one added after a recovery, is asked once more with the next record it takes.
- **A relay that says the record is not newer (400) starts it over too, but doesn't settle it.** It may have taken the recovery when its answer was lost, or it may refuse it, as one whose file for the network is full does. The answer doesn't say which. So one that refuses for good is asked once more about these records after each record the founder signs, and not in between.
- **The list of who is out still goes after them.** From then on a relay refuses what a computer on the list signs, so the list waits until the relay has answered about each such record again.
- **What it doesn't change:** what was kept before the recovery and refused goes on taking turns, this founder's own too, but for what they signed after an earlier recovery that the relay missed. The new founder's removals wait behind what others signed since the recovery, but each request goes at once, without a wait between them.

## 2026-12-30: D83. Everyone in a shared room writes there, over the network they share with its home

A shared room went to both sides (D81), and only the computer that opened it could write there.

- **A write goes to the home over the network the two have in common,** as the room came. No computer passes one on for another.
- **The home asks again at each write.** The one who writes is a member of the network the write came over at that moment, and not removed from the other as far as the home knows; the home is in both networks; and the link counts by its own marks. A card isn't asked for: the home is a member of the network the write comes over and has its record, which is stronger and newer than a card. Anything else is answered as a missing room, so nobody learns more than that, and who isn't in the room is refused before the other network's store is opened for them, which would take longer.
- **What the link stops waits, and isn't held.** A write into a shared room whose link doesn't count here is refused when asked for, and one that waits already stays in the queue, for the 24 hours any write has. It goes when the link counts again, and no other room's waits behind it, but it has a place among the 1,000 writes that may wait for one home. Holding it would ask the person about something that only a mark or the two founders can change.
- **A member bound to either network writes unheld,** also on a computer that is in one of the two alone. The room's own copy says which two these are.
- **The lower of the two networks' rates holds in a shared room.** What a member writes is counted in the network it writes from, over all the rooms here that this one reaches. A computer of either network leaves out for good what is past its own network's rate, so at the higher one a member could write what one side never sees. What is written takes the space of the network the room belongs to, as the room does. The home's own writes are counted in both networks, against each one's rate. Past the lower rate a member's writes wait, and so do the ones behind them for that home's other rooms, so one network's founder can slow the other's members down there.
- **What the home refuses is given up, as in any room.** The home's marks may say no where the writer's say yes. Then the writer's app is told that the write was refused, and not why, since an answer that says more would show the home's marks to the others.
- **No link minor.** Nothing new is sent. A home from before this minor answers a missing room, as it does today.

## 2026-12-29: D82. A relay is asked again about its refused records in turn

A founder's computer asks a relay about at most 256 membership records in a request. Those it refused filled what was left, always the
oldest first. So once a relay had refused 256 for good, a newer one was never asked about again: an introduction refused because the network
was full stayed out after a place came free.

- **The refused records take turns.** Each try goes on after the last one asked about again, and starts over at the end. Radio keeps how far it has come for each relay (`fleet.db` version 41), so a restart doesn't begin again. A try without an answer takes nobody's turn. When a full relay is sent only the removals (D79), that try passes over the refused introductions until the next time round: the relay has no place for them yet.
- **None is dropped.** The relay's answer doesn't say whether a later try could help, and a record dropped wrongly would keep a member out until somebody signs a new introduction.
- **What the relay hasn't answered about still goes first,** in the order it was kept, and so does what D80 sends before a recovery.
- **The wait grows with the refused records.** Tries back off to one in 10 minutes, and each takes at most 256. Something the relay takes starts them quickly again. We expect an ordinary network to have fewer than 256. Whoever stole a founder's key can sign thousands, and so can an admitter in a few hours, on a full relay. A refused removal waits its turn too, and until then the relay goes on carrying the computer it removes.

## 2026-12-29: D81. A shared room's home sends it to both sides

A room shared with a linked network stayed on the computer that opened it (D74). That computer is in both networks, and the
others may be in one alone, so how the room reaches them was left to decide (SECURITY N7).

- **The home sends to each participant over the network the two have in common.** No computer passes a room on for another, and a link never carries a third network's room, because the push names the other network and the one it goes to must have a link with it that counts.
- **Each side knows the home by the key it has there.** A network is told no key of another (N2), and a card for the home's other key would tell exactly that. One case is left: a home that signs the other network's cards itself is named on them as their signer. The rooms store keeps the opener's key in the room's own network; the push replaces it on the way out.
- **Every participant checks everyone in it.** N7 asks for the other network's member list as its founder signed it, never the home's word. So the cards (D72) go first, over the same link, and a Radio refuses a push that names a key it can't show. Refusing the whole push, and not leaving that part out, loses nothing: the home keeps what the participant holds and sends the rest once the card is there.
- **Somebody who left must not stop the room.** Their place is part of the numbering of the participants, and no new card can be signed for them. So the home names those who ended, and a Radio that can't show them keeps the place and leaves out what they wrote and set. It believes this only of keys it can't show itself, so it gives a home no new way to put words in anyone's mouth. What is left out never comes later, as the home counts it as sent. Only a removal ends somebody: of a key the home doesn't know it waits for the card, because a guess would lose their words for good.
- **Somebody taken out of the room still needs a card.** Their place is in the numbering and what they wrote is in the room, so the home has it renewed as long as they are in their network. Without it nobody invited later could be shown the room.
- **What is known of a removal comes before a card.** A card lasts up to 14 days. The home is in both networks and hears of most removals sooner.
- **A copy says which network it came through.** A computer in the linked network alone knows nothing of the room's own, so its copy has the network it is in as `network`, which every check of a network's rooms goes by, and `theirs` in the store says that the room belongs to the other (`rooms.db` version 27). On the socket the two look alike for now: no app asks yet.
- **An older Radio is sent nothing** (link minor 25). It would refuse the field, and without it the room would look like one of its own network with strangers in it.
- **The signer goes by its own marks too.** Until now a founder's computer signed for anyone who asked while the two records named each other. The link now asks Radio before it signs, for all of that network's links together: an ask doesn't say which one it is for.
- **The room is read only where the link doesn't count,** for the person and the room's own members too (N7). Nobody on the other side would get what they write. Invitations still go by their own rules, and somebody can always be taken out.
- **What others write waits for the next step.** The home still takes nothing over a link into such a room, so a computer with a copy refuses a post there and queues none.

## 2026-12-29: D80. A relay is asked about what waits from before a recovery, and then gets the recovery

D79 sent a relay the recovery first and the membership records after it. Once a relay goes by the new founder it refuses what the replaced one
signed. So a removal it had missed was lost, and it went on admitting the computer that was removed. No op signs a recovery yet, so this is settled before one does.

- **What the new founder's computer kept before the recovery goes first,** in the order it was kept: the newest 4,096 records, and not only one request's 256. Whoever stole the replaced founder's key can sign as many as they like, so without an end they would choose how long the relay goes by them. The network's record waits until the relay has answered about each of them once. It is so for every relay, since the new founder's computer can't tell which of them missed something.
- **A first answer counts as progress,** so the push goes on at once and only waits longer when it has asked about everything. What is older than those 4,096 goes after the recovery, ahead of what the new founder signs, and would otherwise hold their removals up for hours.
- **What the relay refuses holds nothing up,** and neither does a request it can't read or has no room for (400 or 413): all of that request's records then count as refused. Only a relay that can't be reached, or fails, is waited for: it would hardly take the recovery then, and what it had missed would be lost.
- **Until those answers are in, the relay goes by the replaced founder's record,** a thief's too. That is one request for each 256 records, or two, so 32 at most, sent without a pause while the relay answers. A computer that joined kept only what came after that.
- **Introductions go too, whoever signed them with the replaced founder's key.** A thief could have given them to the relay themselves until that moment. The new founder's computer and the members' Radios count those computers as members already, and the relay should carry whom they count. The new founder removes whom they don't want, and that reaches the relay as well.
- **On a full relay the new founder takes the replaced one's place.** The new founder's computer can't tell whether it has a place there, and a newcomer sent before the recovery may take the last one. Whom the recovery key replaces is gone or is a thief (D76), so their computer is the one to go. The relay does this itself, only when it is full, and stays within its limit. Radio doesn't send that computer there again, and the relay refuses what it signs from then on, even where the new record names it an admitter or a moderator. The replaced founder's own leave goes after the recovery, so that Radio doesn't give their place to a newcomer.
- **It also gets the recovery to a relay that a thief had filled,** which D79 left out until somebody left. What is left is a full relay that no longer carries the replaced founder, who may have left it: that one gets the removals first, as in D79.
- **A place that a removal frees goes to an introduction ahead of it.** Those records are sent once more when the relay took some and refused others, since the place would be no use to that member after the recovery. That is within one request's 256 records.
- **Still lost, when the replaced founder signed it and the relay did not take it before the recovery:** what is older than the newest 4,096; a request's records, removals included, when the relay answers 400 or 413 to all of it, as one whose file for the network is full does; an introduction refused because the network is full, or because the relay takes at most 1,000 by one computer in an hour, whenever they were signed; a removal that this computer held and that counts only after the recovery; and what a founder in between signed, on a relay that missed two recoveries.
- **An admitter's records that the relay did not take are lost the same way when the new record doesn't name that admitter.** A relay that never heard they were one takes nothing of theirs before the recovery but their own leave.
- **What a loss does is what it did under D79:** it keeps somebody out of that relay, or leaves in a computer that the members' Radios refuse.
- **An older relay refuses a full network's new founder,** as before, until a place frees or the relay is updated. The record stays due, so nothing has to be done by hand. No link minor changes: a relay takes the same requests.

## 2026-12-29: D79. A recovery reaches a relay that missed it

D76 left this for a step of its own. The founder's computer sent a relay its newest network record alone. A relay that was off when
the recovery was signed refused that and each record after it, and nobody sent it the recovery. So it went on by the replaced
founder's record: who may connect, who signs the list of who is out, and which relays the network has.

- **A relay that refuses the newest record is sent the recovery that began its epoch and, once it has taken that, the record again.** It is what a member gets that doesn't take a record (D76). Radio doesn't read why a relay refuses, so one that refuses for another reason is sent the recovery for nothing. That happens only in a network that has had one. A relay that refuses the recovery too (400) is not asked again until the founder signs another record.
- **The same when the founder removes a relay.** One that missed the recovery refused its removal too, and went on carrying the network.
- **A recovery that names a relay this computer hadn't heard of is sent there.** The founder registers a relay with the record that adds it, so a relay new in a record needs nothing sent. But a recovery registers nothing, and whoever signs it may know of a relay the new founder's computer had missed.
- **An answer counts for the epoch it was about.** A recovery may have the same version as the record before it, so a late answer about that record counted as the relay having the recovery.
- **A recovery that names other relays only makes this one drop the network,** as any record does that doesn't name it. A later record that names it again doesn't bring it back: the founder removes it from the record and adds it with a new token. That is better than a relay that goes by a thief's record.
- **A full relay that has no place for the new founder's computer (403) gets the removals first.** One of them may free a place, and then it takes the recovery. The introductions are held back, since a newcomer would take that place. The record stays due until the relay takes it. Since D80 that is only one that no longer carries the replaced founder. A relay the founder removes is asked once, and `relay_told` says that it refused.
- **What the replaced founder signed and the relay missed was lost there,** since the recovery went before the membership records that wait. D80 turns that around.
- **It never takes a new founder whose computer the thief had removed there.** Only whoever runs the relay can help then (SECURITY N13).
- **A removal may take three requests, so the client waits 120 seconds for it,** and not 60.
- **An older relay keeps the old rule** and takes only a recovery that matches its record in everything but the founder and the release key. No link minor changes: a relay takes the same request as before.

## 2026-12-29: D78. The person confirms a link, and says what a first join is

Radio's own alert now asks before a founder's computer signs for a link, and asks what a network just joined is to the person
(SECURITY N7 and N15, on D30, D68 and D71). Both had to come before a shared room is sent to anyone. Until now any process of the
person's could link two networks, or join one as internal and so have a link count.

- **A first join is external until the person says internal.** D30 had a new network start internal. With no answer, the network now has the mark that shows it less: what an unbound assistant writes there is held. A network created here still starts as whoever creates it says.
- **Until they say either, none of its links counts.** External is only Radio's choice so far, and two external networks may link, so without this a link would count with nobody asked. The index notes the network until the person says internal or external (`fleet.db` version 40), and one forgotten before that leaves no external mark behind, since nobody made one.
- **The join itself doesn't wait.** It needs a code and somebody who lets this computer in, perhaps days later, when nobody is at the alert. So the network is there at once, and only its mark waits. That also keeps joining possible where Radio can show no alert.
- **It is the same step as any other change of scope.** Cancel, a timeout or a full queue leave the network external, and the person can mark it any time later.
- **A mark the person made before is not asked about again when it was external.** It was left and forgotten as external, or marked so from outside. An internal mark from outside is asked about: as a member more follows from it, since assistants then post there unheld.
- **A personal code can't take that mark off either.** The personal network links as an internal one (D75), so an `rj1.` code under the id of a network marked external from outside is refused, as for a forgotten one.
- **Asking and agreeing both wait, ending doesn't.** Either signs this person's side of a link. Declining and unlinking only take away, and must work where no alert can be shown.
- **What the alert named is what is signed.** The question is worked out again as it is applied, and any new line in it refuses the step. The `entry` holds the other network's id, epoch, founder and recovery key; its name and this computer's mark of its own network are lines of their own, and the question about a scope names the founder. What would refuse a link refuses it before the alert, and again at the signature.
- **Not at the command line.** The other marks change there while Radio is stopped, but an ask is handed over only by the Radio that made it (D68). So a founder whose computer can show no alert links nothing for now.
- **A shared computer's networks start internal, as before,** unless one was marked external already. It links none, and nobody is there to answer.

## 2026-12-29: D77. A shared room's home gets the cards of both sides

Each Radio in a shared room checks its authors by card (D72, D74), and until now nothing asked for one, so of the linked
network only its founder could be invited. The computer that keeps the room is in both networks, so it can ask in each.

- **The home alone asks, and only for who is in its shared rooms or was just invited.** It knows who is in the room. Asking about everybody in both networks could have thousands of cards signed each week that nobody reads.
- **Both ways.** The linked network's members are shown to the room's network and the room's network's to the linked one, each kept in the store of the network that is to check them. Handing them to the others in the room comes with sending it. The home itself needs none: each network knows it by the key it has there.
- **In the round between networks**, every ten minutes, and at once after an invitation. Founders and admitters that are off can hold it for up to two minutes for each network that is asked, so it stops after one network's cards when another round is asked for, and that one goes on with the next.
- **Only while the link counts on this computer,** by its own marks, read again right before each pair. The founder that is asked still goes by its record alone (a gap in SECURITY).
- **An invitation doesn't wait for the answer.** The socket serves one request at a time, and a founder that is off would hold up every app. So it says that it asked, and the same request later adds the computer. It doesn't add it by itself then: the room may have changed, and a held write may wait for the person's approval of who is there.
- **It asks only for a computer it knows as a member there,** so an invitation for a made-up key asks nobody.
- **Who was invited and has no card yet is kept in memory.** After a restart the app invites again.

## 2026-12-29: D76. A recovery reaches every computer, whatever record it finds there

The recovery key's one job is to replace a founder whose computer is gone or whose key was stolen. As built, a computer could
miss that for good, in three ways (D73, D75). No op signs a recovery yet, so this is settled before one does.

- **An ask says the epoch, and epochs count first** (link minor 24). A thief with the founder's key can sign the highest version there is, so a recovery often has the lower one.
- **The recovery goes along with the newest record.** Without it a computer takes nothing the new founder signs. The one that began the newest epoch is enough, since the recovery key may skip epochs. A computer keeps it with its network's other records already.
- **It is taken whatever else it says.** Before, every other setting had to match the record held, so that whoever has the recovery key changes nothing but the founder. That stopped nobody: whoever has the key can name themselves founder and sign the rest next. But it kept the recovery from any computer that had missed a change, or had heard one from a thief that no other did.
- **What it says then holds everywhere, older settings too.** Whoever signs one starts from the newest record they have. A change they had not heard of is undone, an admitter who was taken out included, until the new founder signs it again. So the op that signs a recovery has to show what it says.
- **It still makes no link.** What the recovery key signs in `links` counts on neither side, and the new founder's first record drops it (D55, D57).
- **In other networks each computer also asks one member at random, every round.** It knows only the founder to ask, and the admitters. The replaced founder is gone, or is the thief, who can answer that nothing is newer or sign something newer each time. An answer ends the asking, so the member at random may be an admitter too. The personal network asks a neighbour already.
- **Whoever hands over a new founder's record hands over the recovery too,** to a member that doesn't take the record. That reaches one with an older Radio, which can't say its epoch, when its settings match: it still goes by the old rule.
- **One epoch has one recovery.** Of two signed for the same epoch, a computer keeps the first it hears, and the other half of the network goes by the other. Signing once more, for a later epoch, settles it. The op has to look for the highest epoch it can hear of first.
- **A computer that joined after a recovery can't hand it on.** It was given the newest record alone. The others can.
- **Relays are left for a step of their own** (D79 is that step). The founder's computer sends a relay its newest record only, so one that was off for the recovery refuses that.

## 2026-12-29: D75. The personal network links as an internal one

The five link ops, `network_link_mark` and the background round take the personal network (SECURITY N7 and N8, on D55, D68 and
D73).

- **It counts as internal, always.** The person has no mark to set on it, and it is as private as a network gets. So it is linked only with a network marked internal. One marked external later stays linked until a founder unlinks, as between any two, but the link counts no more.
- **The same ask, the same yes, the same entries.** Its store is the index itself and its key is this computer's own (`node.key`). Nothing else about a link differs, so there is one set of rules to get wrong.
- **The asks and the linked records go over its own link** (link minor 23). The founder may be off for weeks, so a computer compares what it holds with the neighbour of each catch-up round, and not with the founder as other networks do. Each copy is signed by its network's founder, so it doesn't matter who hands it on.
- **No member cards.** Its computers are one person's, and nobody signs who they are. So nobody comes into a shared room from it, and no room is shared with it: such a room would also be pushed to every computer of the person's as an ordinary one. Both wait for a step of their own.
- **The other network sees the personal network's name and `node.key`.** A link shows each founder's key, and the founder here is a computer and not a person's name. Two networks linked with it see the same id, so they can tell it is one person. The founder that is asked also learns which of its members that computer is.
- **A shared computer in the personal network takes nothing of a linked network.** It asks for no ask or record of one, and refuses each it is sent. The others don't know which of them is shared, so they send it one and answer it if it asks. It can neither link nor share a room, and N8 has its link carry rooms, status lines and deliberations only. It has the network's own record, which names a link by its entry alone.
- **A recovery that doesn't reach every computer stays open, on purpose** (D73; D76 settles it). D73 first asked for it to be settled before a link here. But no op signs a recovery, for this network or any other, so no link can meet one yet, and settling it changes what every network takes as a recovery. It is a step of its own, to come before the op that signs one: the ask for a newer record has to carry the epoch, and the recovery has to be handed on beside the newest record.
- **A stolen founder key can sign the highest version there is,** after which its founder can sign no more, and end no link. Only a recovery could get out of that, so today nothing does, in any network. A limit on how far a version may jump would keep out a computer that was off for long.
- **An ask waits for a founder that is off only while the asking Radio runs,** as in any network (D68). After a restart the person asks again, and a founder that is a laptop makes that likelier.
- **The op that signs hands the record on at once,** to the computers that are on, and the round brings it to the rest.

## 2026-12-29: D74. A shared room names the linked network when it opens

`create_room` and `deliberation_convene` take `shared_with`, the network linked with the room's own (SECURITY N1, N4, N5, N7
and N8, on D68 and D72). It says who may be in the room and who writes there; nothing of the room is sent yet.

- **One other network, fixed when it opens**, as the room's own is, by the store itself. Whoever wrote in the room knew who could be in it.
- **The network's id, not the link's entry.** A new founder ends the link until the two sign again. Then the room goes on under the new one, where an entry would leave it shut for good.
- **Opened only on a computer in both networks, while the link counts there.** That computer can check members of each by its own stores. In only one it would go by what others say of the second.
- **Whether the link counts is asked each time, never kept:** when a shared room is opened, approved or confirmed, when one of the linked network is invited, and when a member bound to that one writes. The person can mark a network anew at any time.
- **One of the linked network comes in by its card, even where this computer knows it is a member.** Every other computer in the room goes by the card, and would refuse an author without one. What this computer knows of a removal counts at once, card or not.
- **A key the room's own network removed comes in by no card of the other's.** That is as far as it goes: a computer has another key in each network (N2), so one removed under the first can come in under the second, and nothing here can tell.
- **A member bound to the linked network is refused once the link stops counting, not held.** It is then what N5 calls another network's. Making the whole room read only is a later step, with ending a link.
- **Nothing goes over a link, either way, until each Radio checks authors by card.** An older one would take the room for its own network's alone. So the home takes no post or status edit into it from an invited computer, and no hide or mute is signed for it: that record would show every member of the room's network a key of the linked one.
- **No option in the command line.** `radio room create` opens rooms of this computer only.

## 2026-12-28: D73. The personal network's changed record goes from neighbour to neighbour, and a link in it keeps nobody out

The personal network can link with another only when its record can change (D55 left both parts open): the change has to reach the person's other computers, and a computer with an older Radio still has to be able to join. Nothing signs such a change yet.

- **Whoever has it hands it on.** In other networks a member asks the founder, then the admitters. The personal network has no admitters, and its founder may be a laptop that is off. The founder's signature is what counts, so any of the person's computers may pass it on.
- **Asked for in the round there is.** About once a minute a computer already compares what it holds with one neighbour. It now asks that one for a newer record first, since the record says who may remove a computer. The link can also hand a change at once to those its founder can reach (`push_network_record`); the op that signs one will call it, and nothing does yet.
- **A newcomer is given the newest record that names no link.** A Radio up to v0.4.0 joins no personal network whose record names one, and an inviter can't tell: the first thing a newcomer says is its ask to join. One with a newer Radio hears the newest record in its first rounds. An older one keeps what it was given: it hears of no later change, a new name or a recovery included, until its Radio is updated.
- **Never one from before a recovery.** It would name a founder who was replaced. So after a recovery found a link, an older Radio can't join until the new founder signs a record of its own, which drops the links.
- **What it doesn't carry yet: every recovery** (it does since D76). A neighbour answers with its newest record when that one's version is higher, and says nothing of the epoch. So a recovery at the same version or a lower one isn't handed on, and a computer that missed one, off at the time, refuses what the new founder signs next. No op signs a recovery. This has to be settled before one does; D75 says why a link here doesn't wait for it.
- **The links stay in the record.** A document of their own would need a version of its own, and an old one could be played back (D55).
- **A personal record that names an admitter or a moderator is refused** when it arrives, as it is at a join: no computer could join a network that has one.

## 2026-12-29: D72. A linked network's members are known by signed cards

A room two linked networks share needs each Radio to check an author against the other network's members (SECURITY N7, on D55
and D59). `radio-link` signs, keeps and passes on a card for each member; no room uses one yet.

- **A card, because most members can't prove who else is one.** A computer that joined was given the earlier members' names with no signature, and an introduction by an admitter who lost the role proves nothing later.
- **The founder or an admitter signs, never whoever hands it over.** The other network already holds the record that names both, so it needs no other key. A moderator isn't enough: it lets nobody in.
- **It says "a member at this time", and counts for 14 days from then.** A list of members signed as a whole would show each network everybody in the other. A card without an end would outlast a removal for as long as whoever hands cards over kept that back.
- **Asked for again after 7 days**, so a founder who is off for a week ends nobody's part in a room.
- **It ends at once with the signer's role, the founder or the link.** All three are read when a card is, never stored with it. The card names the link's entry, which holds the founder and the recovery key, so a new founder starts with none. A role or a link that comes back within the 14 days brings back what was signed under it, if that is still kept or is handed over again.
- **Only for keys somebody asks about, and only while a link stands.** Nothing sends a network's members to another by itself.
- **The founder needs none; an admitter does.** The founder is in the network for as long as the record names it. An admitter may have left while the record still names it.
- **At most 4,096 for one link.** Those that ended make room first, then a new member is refused and one held is still renewed. One card is kept for a member, the newest, so when an admitter signed after the founder did and then loses the role, that member is nobody's until a card is signed or handed over again.

## 2026-12-28: D71. The person marks a linked network they are not in

`network_link_mark` marks, in Radio's own alert, a network this computer isn't in (SECURITY N7 and N15, on D68). Without it only
somebody in both networks could agree to a link, and it never counted for the members of one alone.

- **The person's own step, never the other side's word.** What the other founder says of its network's kind would let a stranger choose which of this person's networks it links with.
- **For one entry.** The entry holds the id, epoch, founder and recovery key the alert showed. A new founder is somebody the person has not been asked about.
- **One mark of a network, not one for each link.** Marked by link, one network could be internal beside an internal network here and external beside an external one, and so join the two kinds. A founder can sign two entries for one network, with two recovery keys, so a mark for another entry of it ends the first, and the alert says so.
- **This computer's own mark wins, and joining drops the other.** A mark made before joining would otherwise come back after the person marked the network anew as a member and left it.
- **An external mark from before is shown, and doesn't decide.** For a network this computer left or forgot while it was external, the alert says so. A join brings that mark back unasked; here the person is being asked.
- **Any member may mark, not only the founder.** Whether a link counts is each computer's own.
- **Asks this computer made need its membership still.** Only a member of the asked network can ask, and signing the asker's side reads that network's own store.
- **No op takes a mark off.** Marked the other way the link counts no more, which is all that taking it off would do for it.
- **The newest 100 are kept.** A mark pushed out only makes a link count less.

## 2026-12-28: D70. A quote travels beside its message, and each computer decides who reads it

Minor 66 brings quotes into the rooms of the personal network and of internal ones (SECURITY N6 and N15, on D66).

- **The message stays the fixed sentence, on the link too.** The quote is a field of its own, so an older Radio that is sent the message without it has something true to show, and nothing that reads messages alone gives the text away.
- **An older Radio is sent the sentence, never the text.** It would show the text as a plain post, to assistants as well. It is asked for its version only when a message carries a quote. A home that is older keeps the sentence for the whole room; holding the post back until it updates would leave the poster waiting for days for something they can do again by hand.
- **The app names the network.** Apps written for minor 62 expect a room of this computer, and a room somebody else sent may have the id they use. Without `network` nothing but a room of this computer takes a quote.
- **Only up, and into an internal network only from an external one.** An internal network's text belongs to its members, and the person is the only one of them who knows the other network. What this computer has no record of counts as private there and as public here.
- **Every quote into an internal network waits for the person.** Others get it, as they get their other posts there. In the personal network nobody else does, so only the tick waits.
- **What another computer sent is checked where it arrives and cleaned again when it is read.** A home refuses a quote it would not serve, so its poster sees that it did not arrive. A copy drops it and keeps the message: refusing the push would hold back the rest of the room. The text is kept as it was sent, so it counts the same size everywhere and a later Radio's additions reach later Radios.
- **No quote is shown in a room that takes none.** By this computer's own mark a stranger may be in an external network's room, and a quote there would be one they made up, with a label and a tick of their choice. It is decided when it is read, so a network marked internal again shows its quotes again.
- **In an internal network the note goes inside the fence.** It may be another person's, and an assistant should not take it for a word of its own person or of Radio.
- **The computer's own name stays here.** A post of the person's in the source, or their seat in its deliberation, is a `person`'s for the others, by the name they gave; where they gave none, the computer's stood for it and the name is `person` too. A computer that Radio knows by its key goes by that key.
- **A quote of a quote is the sentence.** Copying the first quote along would carry a text into a room its person never saw in the alert, under a label of the wrong network.

## 2026-12-28: D69. A quoted result is the answer and each seat's last turn

`quote_post` with `result` brings what a deliberation came to into a room of this computer (SECURITY N6, on D66).

- **The app says "the result", never which messages.** Radio picks each seat's last turn itself. An app that named them could leave out the seat that objected.
- **The last turn as the seat wrote it.** The groups, distances and objections of `deliberation_result` are worked out from the turns. The quote holds the turns, so what a seat meant is there in its own words, and the size goes to text.
- **Only turns of finished rounds.** The result counts no others, and a turn of the open round beside it would read as part of what was agreed.
- **An answer only when the outcome is agreed, with who held out.** Otherwise the quote says how it stands, so nobody takes the largest group's answer for the outcome. An agreement needs only the seats that did not hold out, if they are more than half, so the quote names the others.
- **Refused when a seat's turn has no number.** Turns taken before Radio numbered them can't be found among the posts. Leaving one out would show a seat that objected as one that said nothing.
- **Refused as the result is.** A hide on a turn of any round refuses the whole quote, though the hidden turn may not be in it: an agreed answer can take its words from any of them (D52).
- **Every seat is named with its network, one that took no turn too.** Today they all are of the room's network. A room that two linked networks share will have seats of both, and a quote kept then needs no new shape.
- **The same 12 KiB.** Twelve seats fit when their last turns are some 600 characters each. A longer result is refused, never cut; the person can still pick messages of it.

## 2026-12-28: D68. A link counts by this computer's own marks, read each time

Five ops ask for, agree to, decline, end and list links between networks (SECURITY N7, on D55 and D59).

- **Marks are read when asked, never stored with the link.** A stored answer would have to be put right at every re-mark, leave, removal and new founder; one missed would leave a private network linked with a public one.
- **A network this computer is not in has no mark, so its ask can't be agreed to here yet.** The ask names its network and founder in the asker's words. Letting the person mark it takes Radio's own alert and the exact entry they were shown, a step of its own.
- **A mark goes by the entry, not the id.** Anyone can found a network under an id they know. The entry also holds the founder and the recovery key, so a copy borrows no mark.
- **The answer is always the whole list.** What an ask or a yes led to is there at once, and an app has one shape to read.
- **The ask is handed over in the background, until it is answered or Radio stops.** The other founder may be off for days, and the socket answers one request at a time. After a restart Radio can't tell an ask that never arrived from one that was declined, so it leaves both, and asking again is the person's step.
- **The other network's record is passed on whatever the marks.** It may say that a link has ended, and only marks of this computer would hold that back. A shared computer passes on nothing at all (N8).
- **Ending a link and declining an ask are never refused for a mark.** They only take away.
- **Agreeing and the asker's side wait for a relay change.** Both sign the network's next record, and two records of one version would split the network.

## 2026-12-28: D67. An ask to join carries the display name, signed

Since D65 a computer asks to join under a name made from its key, so the person who lets it in had only a fingerprint to go by. `network_join` now takes the name the person chose.

- **It is the record a member signs (D56).** The same words, the same signature and the same checks, so nothing new can be forged, and what the admitter kept is passed on as it is.
- **Beside the consent, not in it.** The consent is signed over the computer name, and every member checks it in the introduction, older ones too. A display name in it would stay in the introduction for good, after the person has changed it.
- **A name that fails a check is left out, and the ask goes on.** The name is a help to the person who decides, not a condition for asking. Without one they see the fingerprint, as before.
- **The first name stays while the computer waits.** The person may read a name and answer an hour later. If the asker could replace it meanwhile, they would let in somebody they had not read about. An ask that came without a name can still add one, as after an update; that is no worse than a name signed right after joining. The joining computer keeps the name it asked with last, and as the newer record that one wins once it is in.
- **In a table of its own until the computer is let in.** The network's records are what members read from each other. A name kept there before the answer would reach them all from someone nobody let in.
- **Flagged against the others who wait too.** Two that ask under one name at once are the case where a person most needs to look at the fingerprints.
- **A refused ask is sent again without the name.** A Radio before link minor 19 refuses a field it doesn't know, and a refusal carries no reason. The hello, which says the version, comes only after joining. So any refused ask with a name is made twice, which costs the asker a second dial and tells the other side nothing.
- **The joining computer keeps its own record.** Its link hands it to the members, so the name arrives even where the one who let it in runs an older Radio.

## 2026-12-28: D66. A quote is Radio's own copy, kept apart from the message that carries it

`quote_post` brings messages of another network's room into a room of this computer (SECURITY N6).

- **The app names the messages, never their text.** An app that sent the text could put words under somebody's name.
- **The message says one fixed sentence; the quote is in a table beside it.** Every path that reads messages without knowing quotes, now or later, then gives nothing away. With the text in the message, each such path would have to remember the tick.
- **`read` takes a `reader`, and no reader counts as an assistant.** An older app gets the fixed sentence or the fenced text, never the parts. The reader is the app's word, as an `author` is.
- **An assistant gets the text only as Radio fenced it.** Parts beside the fence would invite an app to build its own prompt from them. The marker is drawn for each answer, so nobody who wrote a message can have put it there, and every quoted line starts with `> `, so none passes for a line of Radio's.
- **Who wrote each message is kept as it read then.** `read` works that out anew each time (D64), but a quote may outlive this computer's membership, and it is what the person saw when they chose it.
- **The confirmed quote is copied again and compared.** The person agrees to the exact text on the alert. When a message was hidden, a name changed or the network marked anew meanwhile, nothing is posted, and the app has to ask again.
- **Into this computer's own rooms only, for now.** The personal network's and an internal network's rooms are sent over the link, which carries messages and no quotes yet.
- **12 KiB for one quote.** A page of 500 of the largest still fits the 8 MiB answer.

## 2026-12-28: D65. In a network a computer's name comes from its key

In an internal or external network every computer goes by `m-` and the first 30 hexadecimal digits of its key there, in what is sent, kept and answered. Before, a computer sent the name it goes by at home, which told strangers whose it is and joined its memberships together.

- **Made from the key, not chosen or drawn at random.** Everyone works out the same name for the same computer with nothing to send, and a name can't be claimed by a second one. 30 digits are all a computer name has room for: 120 bits, so two keys that share a name can't be made.
- **A name for programs, not for people.** What a person is shown is the fingerprint and the name the computer signed (D56), so the short name needs to be unique, not short to read.
- **The link sets it, not its caller.** A network's link works its name out from its key and the functions that start one take no name, so no later change can pass the wrong one in.
- **The store works it out too.** An older Radio still sends the name it goes by, and one that asks to join could send any. Neither is kept as the computer's name, so nobody is refused because a name is taken, and nobody learns that it is.
- **The name asked under stays with its signature.** The ask to join is signed over it, and every member checks that signature in the introduction, older ones too. So it stays in the ask and in the introduction, and is shown nowhere.
- **`home` and `author_host` answer it as well.** An agent that reads a room may repeat what it reads into that room. The rooms store still holds the computer's own name, by which it knows its own rooms, and only the answer changes.
- **No link minor.** The frames are the same and an older Radio takes the new name as it took the old. Where it already has this computer under another name it keeps that one: until it is updated, it refuses this computer's newer record, and an ask that was waiting there is refused when it is made again. An updated Radio in turn keeps no record that says any other name than the key's.

## 2026-12-28: D64. An answer says whose computer wrote it, as known now

`read`, `status`, `room_invite` and `room_remove` say who is behind each key in a room of an internal or external network, with the names and vouches of D56.

- **Worked out at each answer, never stored with the message.** A name can change and a vouch can be taken back, and an old message under a name that no longer counts would mislead. So an old message shows the name its computer has now.
- **From this computer's own records.** The room's home sends keys only. If it sent names too, it could show a participant under any name.
- **A computer that left has its fingerprint and nothing else.** Its name and vouches are deleted when it leaves (D56), and another computer may use the name since. Its messages stay, and the fingerprint still tells them apart.
- **Keys that start the same are compared within the answer too.** The network's list compares members only; a former member's messages can stand in the same room as a member's whose key starts the same.
- **`participants` stays a list of keys.** Apps read it, so the fuller list is a field beside it.
- **The home sends the key that set a line, and only to a computer that can read it.** An older Radio refuses a push with a field it does not know, so its link minor is asked first. A line whose setter that computer has not been sent yet goes without the key: a line, unlike a message, does not wait for the participants.
- **A copy judges a status edit by that key.** Before, an edit of a line another computer's member of the same kind and name had set was queued, refused by the home and shown as unreachable later. Now the app is told at once.

## 2026-12-28: D63. The person deletes everything a gone network left, together

A left personal network's rooms and keys, and the id of a network forgotten while it was external, are kept with no time limit, and some people are kept out of their own network by them. `network_left_delete` is the way out.

- **One op takes all three.** The keys and the external id are kept because of what could be given away or let out under that id. An op that dropped the keys and left the rooms would open those rooms to whoever signs a record under the id next. With the rooms gone there is nothing to give.
- **All of it is deleted together.** The rooms and the index are two stores, so no one transaction covers both. The index rows are taken out first, uncommitted, then the rooms, then the index commits. A failure before the rooms are gone puts everything back; one after leaves the rows without rooms, which refuses more and never less, and the person can ask again.
- **The person is asked, in N15's own alert.** Any process of this user can reach the socket, and this both deletes for good and drops a mark. The alert says that any network with the id can be joined afterwards, because that is what is being agreed to.
- **An op of its own, not `network_forget`.** That one asks nothing, needs a row, and keeps the external id on purpose. The same name for a step that waits and one that doesn't would mislead an app.
- **The list is an op of its own too.** `network_list` rows have a name, a scope and a state, and a gone network has none of them; an app that read such rows as networks would offer to leave them. Ids can pile up, so the list has pages, and `network_list` stays as short as it is.

## 2026-12-27: D62. An app vouches for the name the person saw

The ops that sign names and vouches (`network_name_set`, `network_vouch`, `network_vouch_remove`) and the one that lists them are how an app gets at D56's records.

- **A vouch request names the name.** A participant may change its name between the moment a person reads it and the click. Radio could vouch for whatever is shown when the request arrives, and the person would then stand behind a name they never saw. So the app sends what it showed, and another name by then is refused.
- **Taking a vouch back is an op of its own.** One op with an optional name would read a request that forgot it as the opposite of what was meant.
- **A change answers the one participant, and the list comes in pages.** A network has no fixed size, and a full list of a large one would not fit an answer. A new name can flag or clear a duplicate on somebody else, so an app reads its list again after one. The flags are worked out over the whole network for every page.
- **The person is not asked.** N15 names the steps that need Radio's own alert, and these are not among them. A name or a vouch can be changed again, it is signed by this computer and no other, and admitting a stranger, which does more, asks nothing either (SECURITY, *Gaps the design accepts*).
- **They have a push of their own beside the moderation records'.** Names are the bigger and the less urgent traffic, and in one push a removal would be sent only after members slow to take a name had answered. While a push runs, a newer name replaces the one that waits. That does not bound an app that sets name after name: past 120 a minute a member refuses this computer's names and vouches, and one refused so, a vouch taken back among them, reaches it only in a later catch-up.

## 2026-12-27: D61. The kinds Radio uses itself are no app's to register

In a room of an internal or external network, the person here has the kind `person` at every other computer. `register` took that kind, so any app could write as the person, past the alert that asks them (N15).

- **`register` refuses `person` and `hidden`, as it does `human`.** `hidden` marks a message a moderator hid, and the contract already told apps to leave it alone. The whole list is refused, not only the one member: an app whose list was half taken would not know which of its members can write.
- **Within this major, though it takes something away.** A new major would leave the old one, still served, open to the same thing. No app we know registers either kind.
- **Members already stored are dropped when the store opens.** Refusing them at each write would need the same rule in every place that reads the list: who is a member, what each is bound to, whether a computer may be shared, the counts.
- **What they had queued is given up, not sent.** The outbox is sent with no second look at who is still registered.
- **Their status lines go from rooms kept here; their messages stay.** A line says what is so now, goes out with every push, and nobody but the person could clear it any more. A message is history, and the other computers in the room hold it under its number. A line another computer's person set carries that computer's key and stays, except one from before lines carried a key.
- **What is held for the person stays.** Approving a held post or line sends it as the person or as a member registered and bound there, so never as a dropped one, and a held turn's seat is checked again.
- **Names are not checked.** A member may have the person's name under another kind. The kind says which it is, and an app should show it.

## 2026-12-27: D60. A write names the network it expects; room ids stay shared across networks

Room ids are shared across networks and the first room to arrive under one keeps it. So a member of one network can send this computer a room under an id the person uses in another, and what an app then writes to that id goes to that member's computer.

- **The app says which network it means.** `post`, `status_set` and `status_clear` take an optional `network`, and a room of another one refuses the write before anything is kept, asked or sent.
- **Ids are not kept apart by network instead.** That is the fuller fix, but every op names a room by its id alone, so two rooms under one id would leave today's apps with no way to say which: it needs a new major, and a new key in every table that holds a room or its rows. The field is not lost then: it is how such an op would choose, which is why it has the name `create_room` uses.
- **It stays optional.** A required field would break every app of this major. An app that leaves it out is as exposed as before, and one that sends it is still exposed to a member of the same network who takes the id first (SECURITY, *Gaps the design accepts*).
- **The deliberation ops do not take it.** They write only into rooms this computer opened, so a room somebody else sent takes none of them.

## 2026-12-27: D59. The founder who asks is the only one a link waits for, and a new founder's record travels with the one it replaced

One network's founder asks another's to link. The one who asks is a member of the other network too, so the ask goes over that network's own link, to its founder, and needs no new way in.

- **The ask is signed with the asking network's founder key** and names the asker's key in the other network. Every member of a network holds its record, so a record alone doesn't show who asks; and an ask one member made is of no use to another.
- **Agreeing is signing.** The founder who is asked signs the entry (D55), and its record goes to its members as any change does, the asker among them. No separate yes is sent or kept.
- **The asker signs its own entry only while its ask is open.** Closing the ask is therefore enough to stay apart, also when the other founder is off and doesn't hear of it. That founder may then have an entry that links nothing, until it unlinks.
- **A decline isn't told to the asker.** The ask is gone there and stays open here until the asker takes it back. An answer to a refused ask gives no reason either, as for every other record.
- **A new founder ends every ask** waiting or open in its network's store. One another network has open to the founder before it can't link anything, and stays there until it is taken back. The new founder signs a record of its own before it asks or agrees, because the other side takes no link from one the recovery key signed.
- **A new founder's first record drops the links the one before signed.** That one's key may have been stolen, and carrying its links along would renew them each time the new founder signs anything, a role or a rate too. It links again with whom it chooses.
- **Agreeing is to one entry, not to a name or an id.** The asker may put another record in the place of the one the founder was shown, and a stolen founder key can ask with a recovery key or an epoch of its holder's choosing. The entry covers all of that, so two founders who compare it outside Radio see any of it. Asking for proof of the epoch as well was left out: whoever has the key picks another recovery key instead, and nothing the ask or the asked network's store holds shows that. A thief who asks with the real ones has the real entry too: then only the other founder's word tells, and the recovery ends the link.
- **A copy of a network's record holds two when its founder was replaced:** the newest one the replaced founder signed, which the link's entry is for, and the one the recovery key signed. A computer that has neither can check both against its own network's entry, so it knows at once that the link has ended. With the first alone it would count a stolen key's records.
- **A network is shown only to one its founder named.** The other one's entry alone isn't enough: any founder can write an entry without being asked. So a copy is of a record that names the other network, or of the first one after it that no longer does, which is how the other learns that the link ended. One exception: a recovery is shown wherever a record of the founder it replaced is held, or a stolen key that named a network in secret would keep its link there.
- **Whoever is in both networks brings the copy** (the ops, which aren't built, will call for it); the computers of one network then pass it on among themselves, from the founder outward, as moderation records are. Nobody has to be trusted for it: the entry and the signatures vouch for the copy. Somebody who is in both and holds a newer one back only delays it until another member brings it.
- **Members compare their copies in the pause after the network record's round,** and stop when that one is due again. Each round dials a connection of its own and a member takes only four from one computer at a time (D57), so a round beside the others would be one too many. The founder goes on after the member it was done with last.

An ask is at most one signed record, so 64 wait for one founder, 4 of them from one member, who may ask 10 times a day.

## 2026-12-27: D58. What waits while the person confirms a turn or a deliberation

A write by the person into another network waits for Radio's own alert (N15). A post or a status line can simply be late. A turn can end a round, and a deliberation has seats and a time box, so these are settled here.

- **A turn that waits is not counted, and the round does not wait for it.** The alert can stay up for two minutes, and an app could ask again and again, so a waiting turn that held the round would let any process on this computer stop everybody else's. The other seats, a step and the time box go on.
- **It counts only in the round the person was shown.** A turn answers the drafts of its round. If that round has ended, the turn is refused, and the app may ask again. A held turn is different: it waits for a review that can take days, so it counts in the round open at approval.
- **One turn waits per seat.** A seat has one turn a round, so a second text would only be refused after the person had confirmed it.
- **A deliberation is opened, and its time box starts, when it is confirmed.** Its room id is not kept for it: a kept id would block a room opened under it meanwhile for a write that may never come. Only one ask for an id waits, in any network, so a second ask is told that one waits.
- **A room with no author is the person's, and so is one that names a `human`.** Both wait. A member's room is held, as before.
- **Clearing a line that a room kept here does not show asks nothing.** Nothing is written, so there is nothing to confirm.
- **Steps with no text do not wait:** a step, a time box, an invitation. N15 is about what leaves in the person's name (SECURITY, *Gaps the design accepts*).

## 2026-12-27: D57. Names and vouches are read from the founder, or from two others while it is off

A computer hands each name or vouch it signs to every member it can reach. One that was off reads them later, and nothing in a record proves that no newer one exists, so it matters whom it reads from.

- **The founder is asked first, and alone is enough.** The founder names the admitters, so a network already takes its word for who may vouch. While the founder can't be asked, two others are read from,
  admitters before moderators: the first may be the very computer a vouch was taken back from, or the holder of the name, and it could leave that out. If only one can be reached, its list is taken and the next round tries again.
- **The founder reads from every admitter and moderator,** since any of them may have been handed a name while it was off.
- **Whoever is read from is handed the reader's own records that its list lacked.** Otherwise a name signed while the founder was off would reach it only if that computer signed again.
- **Two records of one version are told apart by their signatures.** Without that, two computers that heard of them in different orders would keep different ones for good. Which one wins means nothing: a signer that wants one to win signs a higher version (all but the highest there is, which only a program of its own would sign).
- **Names and vouches are in one table, in the order this computer took them,** so one number says how far a reader got. A record that replaces another goes to the end, and a number is never used twice, so a reader neither misses one nor
  starts over. The two tables of version 31 were in no release and nothing filled them, so version 32 drops them.
- **How far each list was read is kept in memory only.** A restart reads the lists again, which also finds what a round missed. A new founder or admitter sends the reader back to the start, and so does a member that left and came back. Any other new record of the network, and a new member, send it back to what it refused before.
- **An older Radio is sent none of it.** The link's hello is asked first, and it carries no name, build or processor of this computer's, only made-up ones. The answer's build and processor are made up too on a network's link; its name is still the computer's own.
- **Names have allowances of their own,** apart from the moderation records': a member that uses up one can still hand over a removal.
- **They are read in the pause after the moderation records,** and cut off when those are due again. Each round dials a connection of its own, and a member takes only four from one computer at a time: the pooled one, the network record's
  round, one of these two, and a room check. A third round beside them could have taken the place a room's push needed. (As a link starts it also tells each member of a stored choice to work together, over one more.)

## 2026-12-26: D56. A vouch is for one key under one exact name, and counts only while its signer may vouch

N12 says that an admitter may vouch for a name and that a name a second key claims is flagged. This is what the records and the store hold it to.

- **The founder may vouch too, not only the admitters.** The founder names the admitters, so leaving the founder out would only mean one more step.
- **A vouch names the key and the exact name.** When the participant signs another name, the vouch stops counting, and it counts again if the old name comes back. A vouch for the key alone would let somebody be vouched for as one name and then take another.
- **Whether a signer may vouch is asked on every read,** not only when the vouch is taken. An admitter's vouches stop counting as soon as the founder's new record arrives, and nobody has to sign anything for that. They count again if the founder names the same computer again.
- **Both holders of a name are flagged.** The store can't tell who had it first: a version is the signer's own word, and two computers hear of the names in different orders. The vouch is what tells the two apart.
- **Names are compared without case, spaces, common punctuation and compatibility spellings.** Look-alike letters are not caught (SECURITY, *Gaps the design accepts*). `icu_normalizer`, which the link's own dependencies already bring in, does the Unicode part.
- **A name is refused, not repaired, when it holds an invisible character,** since it is signed: what a repair would leave may not be what was meant. Only two things are changed when a name is typed: its blanks (a run of them, a tab or a line break included, becomes one space, and those at the ends go) and its Unicode spelling, which becomes NFC. A record that comes from another computer is held to that form as it is.
- **A fingerprint is the first 16 hex digits of the key,** the 64 bits N12 asks for. Two that match are shown as whole keys.

The newest version of a name, and of each signer's vouch for each key, replaces the one before. So the store holds at most one name for each member and one vouch for each member and signer, and keeps the rows of a computer a moderator removed. That is no fixed number: a founder who keeps naming other admitters could have every member vouch for every other. Only the founder can bring that about, so the store has no cap of its own.

## 2026-12-27: D55. A link's entry names the other network by its founder's keys, not its id alone

A link between two networks is two entries, one in each network's signed record, and it stands while each names the other. Someone in only one of the two networks has to tell the other's real record from one
made up under the same id, and an id is a random number that proves nothing. So the entry is a hash of the other network's id, epoch, founder and recovery key. Whoever holds both records can check the link,
with nothing else to sign, send or keep.

- **The record's form is unchanged.** `links` already took up to 8 values of 64 hex digits, and no release has put one there, so a Radio of v0.4.0 takes a record with a link and keeps it.
- **A new founder ends the link** until it is signed again. What the recovery key signs in `links` never counts, so it can't renew one, and the founder it replaced may be the one whose key was stolen. The other side learns of it from
  the record the recovery key signed, which it can check because it holds the network's earlier record. It keeps that one under the old entry, so nothing the replaced founder signs counts again. A computer with no earlier
  record can't tell, so what passes records on has to bring that one too.
- **Nothing else the recovery key signs is kept,** or that key could make a link its network's founder never signed. So a new founder signs a record of its own before it is linked again.
- **A record doesn't prove a right to its id.** Anyone can write another network's id and recovery key into a record and sign it as its founder. So a network linked here is linked again only under the founder its newest
  record here names, and for any other the founder unlinks first.
- **A separate signed document for each link was left out.** It would need a version of its own, and an old one could be played back after the link had ended. The network's record already has a version and one
  signer.
- **The other network's record can come from anyone,** because its signature and the entry say whose it is. One not newer than the one held is left.

The personal network can't link yet: an older Radio joins no personal network whose record names a link, and nothing carries a changed personal record to the person's other computers.

## 2026-12-26: D54. A participant's block is this computer's own row, applied only when it answers

Each person may block a participant on their own computer (N13). The block has to be invisible to everybody else, so it must change nothing this computer sends.

**It is applied at the answer, never at the store.** `read` leaves out everything the blocked key wrote, from before the block too, and `status` the lines it set. Copies are kept, pushed, numbered and counted as before. Dropping a blocked participant's messages as they arrive was left out: a home that dropped them would send the
others fewer, a copy would ask for the gap again, and a block taken back would leave holes.

- **One row for each network,** in that network's store, by the participant's key in it. Each network has its own keys, so a block can't follow a person into another one, and nothing here says two keys are one person.
- **Not `network_computer_block`.** That one refuses the computer's link, which the other side notices, and takes messages from everyone else in the room when the blocked one is its home.
- **Left out, with no sentence in its place.** The person blocked them and knows. Numbers are skipped, as with a mute (D43).
- **A line of unknown setter is left out** on a copy, while somebody of that room is blocked. The status in a push names no setter, so the copy looks for the message that set the line. One whose message it lacks could be the blocked participant's. A long list of participants comes 128 at a time, so in a room with that many the blocked one may be among those still to come, and any block counts.
- **A blocked moderator still moderates.** Their records count, or anyone could undo a removal for themselves by blocking who signed it.
- **No alert.** A block gives nobody anything and can be taken back. The scope marks ask because they let something out.

A block is of a key, not of a person, and it goes by the author the room's home names. SECURITY N13 lists what still gets through.

The room itself stays in the list with its title when the blocked participant is its home, since the others' messages are in it. The person can leave the network, or its founder remove the participant, for more than this.

## 2026-12-26: D53. On Linux, Radio can install its own newest release

On a Mac, the apps that bring Radio keep it new. A Linux server may have no such app, so a script run by a
systemd user timer does it there, and only where someone turned it on.

**It installs through `radio install`, never beside it.** The script downloads and checks; the new copy's own
install command replaces, keeps or puts back, as for any app (D6). So the rule that a newer Radio is never replaced
is still written once. That command needs an app's name and a program to run for its messages, so the updater is the
app `radio-updater`, and its program is `false`, which refuses every message.

**Newest means what GitHub calls the latest release,** read from the address its `releases/latest` page
redirects to: no token, no JSON, and no drafts or pre-releases. Anything but a `vX.Y.Z` tag of this repository
is refused.

**A release that doesn't install is tried again after a day, not every hour,** because each try restarts Radio.
So is one whose archive doesn't match its checksum or holds no radio that can run, because each try downloads it
again. What goes wrong on the computer itself, such as a full disk while unpacking, is tried again by the next run,
and the network being away is not a failure.

**The checksum file proves the download, not its maker:** it comes from the same release as the archive. Until
releases are signed, whoever can publish a release here can run code on a computer with the timer on.

## 2026-12-26: D52. A hide also covers the status line a message set, and refuses a deliberation's result that may quote a turn

A hidden message could still be read in two places: in the live line it had set, when it was a status edit, and in a deliberation's result, when it was a turn. Both now go by the records held when they are
answered, as the message itself does (D44), and nothing is marked in a store.

**A status line is left out of `status`,** on the home and on every copy. It isn't answered as a stand-in, as a message is: a room's lines say how things are now, and a line that says only that something was hidden says nothing. The history still shows that a
message was. A line belongs to the message that set it, found by the time both were written and by its words. So a hide covers one edit: the same words set again are a new message and a new line.

**A push carries a stand-in line in its place.** The status in a push is the room's whole status, so a line left out would be gone from the copy, and nothing sends a quiet room's status again after an undo. The stand-in is named `hidden-` and the
number of the message, because the key is part of what was hidden. A copy that holds that message shows the line again from the message's own words once no hide stands, and one that only got the message's stand-in is sent the message itself (D49). So an
undo needs no frame of its own. An older Radio shows the stand-in line as an ordinary one, and after an undo until the room's next message.

**A deliberation's result is refused while a hide stands on any of its turns.** An agreed answer can take its words from a turn of any round, and one with parts taken out would be another answer under the same name. Asking which turns a result happens to quote was left out: a moderator who hides a turn
means its words, and a rule that has to follow every way a result is put together is one that can miss some. The cost is that one hidden early turn holds back a result that no longer quotes it; the undo gives it back, unchanged. A record from before Radio kept its turns' numbers can't say which messages were turns,
and nothing in a record tells whether it is one of those. So a hide of any post a seat made before the first turn the record names, or of any at all when it names none, counts too, the question included when a seat asked it. Only what the room's home wrote counts, since only its own members take turns, so a
participant who posts under a seat's name can't hold a result back.

The signed record is as it was.

## 2026-12-26: D51. A room's home tells its participants who is out of the room, together with the secret

A home that took a participant out of a room (`room_remove`) told nobody. The others' computers went on comparing the room's secret with theirs (D50), so the one taken out learned who came
after them, and could put the sentence about the home on a newcomer's screen, where nobody could clear it.

Now the frame that carries the room's secret (D42) also says which places in the list of participants are out. The home sends it again to each participant still in the room when one is taken out or let back in. A
copy that has it neither asks nor answers someone who is out, and what it found with them earlier shows nothing.

- **In the secret's frame, not one of its own.** A comparison needs the secret, so a newcomer whose secret and list come together never asks somebody who is out. With two frames there would be a moment between them. No
  release has sent or taken that frame, so its form changed in place; an older Radio resets it and still gets its rooms, as before.
- **The whole list each time, as places.** It is at most 999 small numbers. A list replaces the one before, so an invitation back is a list without that place, and one that was lost is made good by the next.
- **The key still goes to everyone.** A message names its author by key, and an earlier one must keep its author, so a newcomer gets the keys of those who are out too.
- **Nothing found is thrown away.** When somebody is let back in, what the comparison found with them earlier counts again, without a new ask.

The home sends it to those it has a connection to, as it does the secret, and dials nobody for it. So in a quiet room a copy may hear only with the next message, and until then it asks and answers the one taken out as before. That
computer usually knew who was there. One that was off, or was taken out before it was sent the room at all, can still learn from such a copy that it is in the room. Whoever comes later hears from the start.

Nobody tells the computer that was taken out. For the thirty days it keeps its copy, that goes on asking whoever it hasn't settled with, down to every six hours, and gets `no_room` from everyone who has heard.

One copy can hold the secret without the list: one put back from an older store, which knows fewer places than the list names. It refuses the list and keeps the secret, since a hide needs it, and may ask somebody who is out until the room's next message or participant brings it the rest.

What it opens: a home that lied about the secret can now also say that whoever differed is out, and the sentence goes. It could already keep two participants from comparing by leaving them off each other's lists (SECURITY N13).

## 2026-12-26: D50. Participants compare a room's secret with each other, and keep what they found

A home can send two participants different secrets (D42), and what a moderator hides or mutes then does nothing on some computers without a word. The people it was done to can't tell alone, and the
home is the one computer that can't be asked. So two participants compare over the link between them, which the home can't read or change.

One asks with a proof made from its secret: a hash of the secret, the network, the home, the room, who made the proof and for whom. The other makes the same proof from its own secret, keeps
whether it matched, and answers with a proof of its own, which the first checks the same way. So one exchange tells both, and neither takes the other's word: "it matches" can't be said without the
secret, and a proof sent back to its maker names the wrong two computers. The secret is 32 random bytes, so nobody who sees a proof can guess it, and a proof covers no message. A fresh number in each
proof was left out: a proof is good only between the two computers it names, and the link has already proven both.

A computer asks and answers only the participants its own copy of the room lists. Everyone else gets one refusal, whatever the reason, and so does a participant while either side has no secret yet, so
a secret that is late shows no line. The home is never asked and never answered.

The outcome is kept with the copy, so two computers settle a room once and are not dialed again for it. Most participants have no connection to each other, so asking means dialing. It runs on
a thread of its own, so a computer that is off never holds back a push, and is tried again after ten minutes and then ever less often, up to six hours. Each turn dials a connection of its own and closes it, because one
kept open would hold a place on both computers for ten minutes, and the members of a big room would fill each other's places.

The line says that the home *may* have sent different secrets. A participant whose Radio was altered can answer nonsense, which puts the line on the other's screen, and nobody can tell that from a home
that lied. So the line changes nothing else: no message is hidden, no one is refused and nothing is signed. It goes when the only one who differed is out of the network.

A copy wasn't told whom its room's home took out of the room, so it asked and answered them too. D51 changes that.

## 2026-12-25: D49. A lifted message is sent once, in a frame of its own, to those who only got the stand-in

A push only adds to the end of a room, so a participant that was sent a stand-in (D44) kept it after the hide was undone. Now the room's home sends them the message itself. A push that goes back would
have sent the whole room again from there, and an older Radio would have taken it as a room that lost its place.

The home keeps one row for each participant it is about to send a stand-in for a message, written before the push goes out, since the answer can be lost. A row says only that. Whether the
hide still stands is asked as everywhere else (D43, D44), from the records held then, and once more just before the message goes; so a message hidden again meanwhile, or one for
somebody taken out of the room, isn't sent. The row goes when the participant has answered.

The frame carries what a stand-in replaced and nothing else: the author's kind and name, and the text. The author's key, the kind of message and the times are the ones the participant already holds, because the rate, the mutes and the
thirty-day prune go by them, and a home must not be able to move them later. The participant puts the message only where it holds the stand-in, only when the link's own key is that of the room's home, and
only while the text fits what its author may write in a day; a message it holds is never changed. When there is nothing to replace it answers as if it had, so another member can't
learn whether a room is held there.

New room messages go first in each cycle, then the lifted ones, all of them within one turn. The rooms' part of a cycle ends at the first participant that can't be reached, so the rooms of those after it can wait for one such turn. The lifted ones aren't held back until all rooms are out: with many participants off, they would never go. The home looks at 128 stand-ins a cycle, about five seconds when it is idle, and goes on to the next ones also when a participant couldn't be reached, so one behind many that are still hidden, or for a computer it has no connection to, waits longer.

A participant that is off is reached like one owed a new message. An older Radio resets the frame and keeps the stand-in. It is asked again after 30 seconds, then less and less often, down to every five minutes, and its rooms go on meanwhile. So is one that takes more than two seconds to be reached and answer.

## 2026-12-25: D48. A relay hands a removed computer the founder's word that it is out

A member that refuses a removed computer hands it the signed removal (D47), but a relay that holds the founder's list (D46) refuses it first and said only `not authorized`. One that
was off when it was removed, with such relays as its only way, found nothing but silence. Now the founder's computer signs a short notice for each key on the list, and the relay hands a
computer it refuses that computer's own notice, as the text of the refusal. The notice says that this key is out of this network, as of one version of the network's record, and nothing more.

- **The relay's own word counts for nothing.** The computer checks the notice against the founder its own copy of the network's record names. A relay could otherwise put anyone out of their own network.
- **It names no moderator.** The signed removal itself would have shown the relay who removed whom. So the removed computer learns that it is out, not whose key signed it, unless a member tells it too.
- **Not the whole list.** It proves as much, but would show each computer that is out who else is, for as long as it kept asking, and a long list doesn't fit in a refusal.
- **Not a sealed removal,** which the relay would carry without being able to read it. It would need a second kind of encryption in Radio to say little more than the notice does.

The computer keeps the notice, not a mark that it is out: as in D45, whether it is out is asked each time. A notice counts while the record held names the same founder, and doesn't name this computer a
moderator in a version newer than the notice's. So an old notice changes nothing once the computer holds the record that let it back in, a notice from a founder the recovery key replaced ends with them, and a relay that lies
can only repeat what the founder did sign, and only until the newer record arrives. A moderator the founder removed gets a notice as new as the record that names them, so it counts. For that, the list
goes to the relays again whenever the network's record changes while somebody is out.

No release has sent or taken a list, so its form changed in place: a relay and a founder's computer built between D46 and this one don't take each other's. A relay's folder with an older list of up to 5,000 keys still opens, and keeps
refusing whoever is on it, without a notice, until the next list.

What it costs: the list is about three times as long, so it holds at most 5,000 keys, not 8,192, and stays within the 1 MiB a request may have. A relay learns nothing it didn't know.

## 2026-12-25: D47. The refusal itself tells a removed computer that it is out

A participant a moderator removed was out at every computer that held the record (D45), and nobody told their own. It found its links refused, so the
person saw rooms go quiet and posts wait a day. Now a member that refuses or closes that computer's link puts the signed removal in the reason of the close. The removed
computer checks the record as it checks any other, keeps it, and from then on answers the network as one it was removed from.

- **It opens nothing.** The reason travels in the packet that ends the connection. No stream is served and no request is answered, and only the computer the
  record is about, proven by the handshake, gets it. A request of its own that asks "am I out?" would have been one more thing a removed key may ask for.
- **It proves itself.** A member's bare word could put anyone out of their own network. The record is signed by the founder or a moderator, and the computer's own copy of the network's record says who
  they are. So it also shows a removed person whose key signed it, as it shows every member; Radio's answers don't say it.
- **It is told once by being kept once.** A member can't know whether a close arrived, so each refusal carries the record, and a computer that holds it takes no notice.
- **A computer that is on may have no connection open to anyone.** So the one that signs the removal dials it once, and closes with the record.

What it doesn't reach: a relay that holds the founder's list (D46) refuses the computer before any member can. One that was on when it was removed has usually been told by then, by the dial or by a
connection it had, but the dial is tried once and not while the signer's own link is off. Where such relays are the only way, one that was off, or that the dial missed, was never told; D48 has the relay tell it.

As in D45 nothing is marked. Whether this computer is out is worked out from its own store at each answer, by the rule it uses for everybody else. Its link goes on running, and about every ten minutes it asks the
founder for a newer network record, as every member does. While it is out that ask is refused. Once the founder has named it a moderator it is answered, and this computer is in again by itself. That is as in D45: naming doesn't undo a removal the founder signed.

A membership removal takes the network's record away from the computer it is about, once that computer gets it. It reads the same: `removed`, and refused with the same sentence. It is told by that record alone, never by a refusal, and it is for good.

## 2026-12-25: D46. The founder's computer tells each relay who is out, as one signed list

A removal takes effect at every computer that holds the record (D45), but a relay went on admitting the participant. Now the founder's computer, which was already the
only one that talks to a network's relays, sends each of them the whole list of accepted computers that are out by a removal that counts. The
network's founder key signs it, for that one relay, with a number that only grows, and the newest list replaces the one before. The relay carries every member not on it.

- **Not the founder's own membership removal.** That reaches relays today, but it is for good, while a moderator's removal lapses when the
  founder names that person a moderator, or the recovery key names them founder. A list says nothing about who is a member, so who isn't on the
  next one is carried again, with no new introduction and no new code.
- **Not the moderation records themselves.** A former moderator's record is believed only from the founder's computer (D38), and nothing a relay is
  handed shows who handed it over, so a relay would come to its own answer. It would also have to hold every record, and would learn who removed whom.
- **Not a field of the network's record.** Every member keeps every version of that, and there may be 1,024.

A relay never leaves out the founder its own copy of the record names, whatever a list says, so a founder the recovery key names is carried at once. Someone on the
list introduces and removes nobody at the relay either, as at every member; they can still leave, and what others sign about them counts. A list ends with the founder who signed it: a relay that takes a record
naming another founder drops it and waits for the new founder's. Otherwise a stolen founder key could leave a list with the highest number there is, which nobody could replace.

As in D45, nothing is marked when a removal arrives: the founder's computer works the list out again each time it looks at its relays, and sends it when it isn't what that relay last
took. A founder with nobody out sends nothing. A relay from before this doesn't know the request; it is asked again each hour, and until it is updated it goes on as before.

What it costs: a relay learns of a removal only while the founder's computer is on, up to about half a minute after that computer does. Until then it carries the
connections, and every member that has heard refuses them.

## 2026-12-25: D45. A removal from the network counts by the mute's rule, and no computer marks it

A moderator's removal works as a mute does (D43): whether a participant is out is asked each time, of the records held then and
the network's record held then, and nothing is marked when a record arrives. A removal counts unless its subject is the
founder of now, or a moderator of now whom the founder of now didn't remove. That settles four cases by itself:

- **Someone named a moderator after another moderator removed them is in again**, for as long as the record names them. A computer
  that learns of the naming first refuses that removal from everyone but the founder, so a rule that let it count would
  give two computers two networks. The founder who names them sees whom they name.
- **A moderator whom the founder removed no longer moderates**, though the record may still name them. What they signed before
  stands, as a removed name's records do.
- **A computer that the recovery key names founder is never out**, whoever signed its removal.
- **What a replaced founder key removed stays removed.** A record can't prove whether the founder or a thief signed it, or when.
  Letting all of it lapse would let back in everyone the founder had ever put out. The new founder undoes a thief's removal by naming
  that person a moderator, and anyone else comes back with a new key and a new code. The other side of the same rule: a moderator the
  old founder removed is back, and moderates, while the record names them, so a new founder looks over that list first.

The computer list is the one place that is asked: a computer that is out reads as removed there, so everything that takes only an
accepted computer leaves it out. Its row stays, and so does an introduction that arrives after the removal, so it doesn't
matter which came first. The history a relay replays sees none of this: it goes by membership records alone, and a relay holds no moderation record. A name isn't
kept from others by a computer that is out: its row is renamed when somebody asks for it.

What an admitter who is out signed is the exception. A computer that has heard of the removal takes no introduction and no removal of theirs any more, and
one that took it before keeps it, exactly as when an admitter leaves the list. Taking it afterwards would be the way back in: a second key of
their own, handed over by a friend who is still a member. Undoing what was taken before would put out everyone they had ever let in. Nothing in an introduction
shows when it was signed.

What the participant wrote stays, as it does when a room's home takes them out: a removal is about who is in, and a hide about what is shown.

## 2026-12-25: D44. A hidden message is answered as a stand-in, and the home sends the same

What a hide does is worked out as a mute's is (D43): when a room is read or a push is made, from the records held then, never marked in the
room. So the order the record, the message and the room's secret arrive in changes nothing, and an undo shows the message
again on every computer that still holds it. The text stays in the store for that.

A `read` answers a hidden message without its text or its author's name, in the words `A moderator hid this message.` by `Hidden`, with
`hidden: true`. A push must stay in number order, and a Radio from before this must take it, so the home puts the same words in the
message's place: an ordinary message to an older Radio. It keeps the author's key, the kind and the times, because the receiver's rate counts by them, and a mute
and the thirty-day prune go by them. A receiver knows the stand-in by its author and its words, not by a field an older Radio
would refuse. Only a home can put it there, so a home refuses a participant's write by the kind `hidden`, and in a room homed here the words mean nothing. A moderator
whose computer only has the stand-in can't hide the message: the hash would be the stand-in's, which matches the message nowhere.

A hide counts for the message whose hash it carries, whoever wrote it, the founder included: the record names no author, so no store could
refuse one, and any moderator may undo it. As with a mute, whether its signer still moderates isn't asked.

When a copy holds another message under a number a moderator hid, the copy's own message is shown with a sentence that says the room's
home may have sent people different messages. Hiding it instead would let a dishonest home make a moderator's hide cover a message they never saw. It says
"may", because a moderator can also sign a hash of nothing. The home itself shows no such sentence: it numbered the message.

A computer the network removes now keeps the records it had, as one that left does; it used to forget them, and what was hidden
would have shown again in the rooms it kept. An undo signed later doesn't reach it.

## 2026-12-25: D43. A record's effect is worked out when a room is read, and a mute says which messages it leaves out

A moderation record holds no time, because a signer could write any, and two computers may hear a record and a message in either
order. Yet both must show the same. So nothing a record does is marked in a room when the record arrives. What it does is worked out each
time the room is read or written to, from the records held then and the network's record of now. An undo, a moderator named or
unnamed since, a founder named by the recovery key and a room's secret that comes late need no work of their own.

For a mute that needs one thing more. "Leave out what the muted participant writes" can't tell what they wrote before from what
they wrote after. Leaving out everything of theirs would take away a history nobody objected to, and leaving out only what
arrives after the record would show each computer a different room. So a mute carries the number of the newest message its moderator's
computer had. While it stands, what the participant wrote in that room after that number is left out of a `read`, on every
computer that holds the record, and the room's home and the participant's own computer refuse new writes. When it is lifted they may write again, and
what was left out shows. Of several mutes the smallest number counts.

A message the home numbered before it heard the mute still goes out in its pushes, since a push must stay in number order; each
reader leaves it out. The number tells members outside the room about how many messages the room had, as a hide's number does.

A mute of the founder has no effect. A mute of someone who moderates now has one only when the founder of now signed it: any other was
signed before they were named. Whether the signer still moderates isn't asked, so earlier records stand. Any moderator may
undo the founder's mute of a moderator (D39), so it holds as long as they all let it: a moderator who undoes it is named in the
undo they signed, and the founder can take them off the list.

`fleet.db` starts its table of records again (version 26). No release has kept one.

## 2026-12-24: D42. A room has a secret that only its participants know

Every member of a network receives every moderation record, and D41's two hashes held nothing an outsider could not
know or guess. A member outside the room who knew its id could try short texts, authors and times until one matched the
message a moderator had hidden, which is the text most worth keeping from them. So a room's home makes 32 random bytes for each
room, and both hashes include them.

The home makes the secret when it is first needed and never changes it: another one would leave every earlier hide naming a
room nobody knows. Someone taken out of the room therefore still knows it, and can still recognise the room and check
a guess. That is accepted; the alternative, a new secret at each removal, would need every earlier one kept and sent for as long as
the room lasts.

It goes to each participant in a frame of its own (`Request::RoomSecret`, link minor 16), after the room, until it says it holds it; again when it has lost its copy, and once each time the home's link starts. In the room's push it
would have been simpler, but a Radio released before it refuses a push with a field it does not know, and would get no room at all.
A participant keeps the first secret its copy is sent. Until it has one, a moderator there can hide or mute nothing in that room,
and the ops say so.

The price is one that no form of the record avoids. A dishonest home can send participants different secrets. A record made with one is, to
someone who holds another, about a room they don't know: they can't tell that it is theirs, for if they could, so could an outsider. D41's case, one number
and two messages, can be seen by the hash that doesn't match; this one can't (SECURITY N13).

One module makes, keeps and reads it (`crates/radio-rooms/src/room_secret.rs`), and no release has carried a record, so it can still be taken out. The record's form is as it was, so
`fleet.db` keeps its version; a hide or a mute that a build between D41 and this one signed names no room any more.

## 2026-12-24: D41. A moderation record names its room and its message by hashes

Every member of a network receives every moderation record, those outside the room included, and a room's id is often made
from its title. So a record names its room by one hash of the network, the home's key and the room's id. A
computer that holds the room computes the same hash; to the others it is a room they don't know, unless they were in it
before or guess its id (D42 ends the guessing). One function makes the name (`moderation::room_name`), and no release has
carried a record, so it can still change.

A hide also carries a hash of the message it hides, and counts only for that message: a number alone could be hidden
before anyone wrote it, and a home could give one number to two messages. The price is that a dishonest home can send each
participant a message that differs a little, and a hide then counts only where the message is the signer's
(SECURITY N13). The hash covers the home, the room, the number,
the author's key, the kind, the sent time and the text, because a hash of a short text alone could be
guessed. A home keeps a time as seconds with a fraction and sends whole milliseconds, which a copy keeps divided
by a thousand, so each side turns its own back into the milliseconds that were sent.

An undo of a hide goes by the number, whatever hash each hide carries. A moderator who never received the message, because
it was hidden before their computer asked for it, could not compute the hash.

Nobody undoes their own mute, since only the founder mutes a moderator. A store keeps such an undo and gives it no
effect, as it does for an undo of a removal (D39), so the order the two arrive in doesn't matter.

A computer signs its own record even when another moderator's record of the same act stands. That one may be refused on
another computer, where its signer is past the cap, so a hostile moderator could otherwise sign an act to a few computers
and keep the others from it.

## 2026-12-24: D40. A moderation catch-up reads a member's records by their place

Each computer numbers the moderation records it keeps, in the order it kept them, and never uses a number twice. One that
was off asks another for what it kept after a place, and remembers how far it read from each. A digest, as the
personal network's catch-up compares, would never settle: two honest computers may hold different records, because one
refused what the other took in time, or because a signer passed the caps in another order.

The place is held in memory only. A restart reads each list again, which costs a few reads and one check of the
network record's signature for each known record, and finds any that was missed. A place an answerer has not reached is read as the start, since its store was put
back from an older copy. If that store has grown past the place again before it is asked, the records between are missed
until the asker's next start.

## 2026-12-24: D39. An undo names one record, so every record is kept

A hidden message or a mute can be undone, by the founder or any current moderator; a removal can't. An undo is a
signed record too, and names the one record it lifts by the hash of what was signed. Named by its target instead, it
would lift or miss a later mute of the same person by which of the two a computer heard first. So each record carries
a random number, which makes the same act signed again another record.

A store that kept one record for each target would then differ: a computer that heard the second of two hides
first would keep a record the undo doesn't name, and go on hiding the message. So every record is kept, and an act
holds while one record of it stands that nothing undid.

A record names a hidden message by its room and its number there (D41 says how). The random id a post is sent under
stays with its writer and the room's home, so a moderator on another computer could not have named it. This holds only
while a home never gives a number out twice, which it doesn't because it deletes no message of a room it keeps.

An undo of a removal, or of another undo, is kept and has no effect. Refused, it would still be held by a computer that
heard it before the record it names, and two computers that heard the same records would hold and count different ones.

Only the founder removes or mutes a moderator. Two moderators who removed each other would each be out wherever the
other's record came first.

## 2026-12-24: D38. A former moderator's record is believed only from the founder's computer

A moderator's records stand after they stop being one, and a new one changes nothing. A signed record can't
show which it is. A time inside it, or the version of the network's record it was signed under, is
whatever the signer writes, so a former moderator would write an earlier one. So the record carries
neither. Each computer takes a record while the network's record it holds names the signer, and keeps
it. One it lacks from someone no longer named, it takes only from the founder's own computer. An honest founder's
computer has it because it took it at the time; nothing checks that. The founder gains no power from it: they may
name anyone, and may sign the same act themselves.

A former moderator's record doesn't stop a current moderator from signing the same act: every record is kept (D39).
Otherwise one that reached a few computers just before its signer was removed would keep the act from the others.

The founder signing the list of records that stand, each time a moderator is removed, was the other
way. It would close the gap left when the founder's computer never got a record, at the price of a
network record that grows with every hidden message and is sent whole on every change.

## 2026-12-24: D37. An app may take files from the person's own computers only

An app has one delivery folder, and since protocol minor 25 an internal network that works together
sends into it too, so one computer there could fill it, or take a name first, and the person's own
computers were refused. An app now sets its folder with `personal_only` (protocol minor 48), and
Radio refuses every other computer's file before it opens the folder.

A separate share of the folder for each network was the other way. It would protect every app
without asking, but only if a network's files landed under other names or in another folder: within a
major nothing changes meaning, and an app finds its file by the name it landed as. The choice starts
off for the same reason. An app that leaves it out keeps what it chose before, so a caller that
does not know the field does not open a folder another version closed. The choice goes with the
folder's row: when the app clears it, or when Radio starts while the app is not installed.

## 2026-12-18: D36. A deliberation's decoded values are cleaned as the room cleans a post

Radio cleans the body before reading the block, then cleans the decoded `draft`, `objections` and
each `items` entry the same way. A hidden character becomes a space whether sent raw or escaped.
An item left empty refuses the turn with the usual phrase, and items left equal count once.
Refusing escaped characters would cost a client that escapes all non-ASCII text a whole turn for
one emoji variation selector that would only become a space if sent raw. `radio-panels` is unchanged.

## 2026-12-07: D35. Radio's screen is a Vue package in `ui/`, shipped as source

Radio's screen is built once, as the Vue package `radio-ui` in `ui/`, and each app installs it with
pnpm as a git dependency pinned to a full commit hash, or to a Radio tag, with a subfolder:
`github:awna-ai/radio#<commit>&path:ui`. A tag can be moved, so what holds an app that pins one to the
code it reviewed is its own lock file, which records the commit the tag named. The package ships its `.vue`
and `.ts` sources and has no build step and no install script, so an app's own Vite compiles it,
and installing it runs no code from this repo. Vue is a peer dependency. The name `radio-ui` belongs
to someone else on the npm registry, so an app never installs it by name or version range. The
package keeps its own lock file, and the gate installs from it unchanged, with pnpm 11.5.3 or later,
and runs its tests. If an app's pnpm can't take a subfolder from git, the fallback is a packed
`.tgz` of `ui/` attached to the GitHub release.

## 2026-12-03: D34. A shared computer's later personal memberships are direct (amends D31)

A shared computer's later personal membership is always direct, because a personal network names
no relays. Its fixed port is given at its join with `--port`: never 7341 and never a port another
membership or the personal link holds. It binds the configured link addresses on that port; its
join and computer record carry those addresses and the port, which is how its peers learn it.
Each membership has its own key, store and endpoint, runs no handlers and serves no clients.

## 2026-12-02: D33. Joining asks through the code's relays

A network join uses a one-shot link with no incoming admission, handlers or topic. Its key stays
under `joining/`, apart from member keys, across `waiting: true` answers and relay-gate refusals.
The code's relay hints pass the local gate before asking, and the admitted signed record's relays
pass it before storing membership. Admission moves the key into `networks/`; a failed write tries to put
it back, preserving the write error if rollback fails. Joined networks start with scope `internal` and their own member link.
The push is now gated in the pusher: marked relays only, with founding stores that never went through recovery ungated. Unmarking after a join stays open because neither reconciliation nor restart gates stored relays, and today only a founder's own `network_relay_*` ops store a newer record.

## 2026-12-02: D32. One running link per non-personal membership

The daemon runs a separate link for each non-personal network in state `member` whose current
stored record names a relay. Its key and admission store belong only to that network, and it binds
only the verified record's relays, in their stored order. Daemon startup and successful leave,
forget and relay removal reconcile all links; a relay-add worker reconciles after storing its
record and before answering. A changed relay list or stopped node is rebound; leaving, forgetting or an empty
relay list stops it. Network links run no gossip, app handlers or clients folder yet. Personal app
operations and computer-record signing keep using only the personal link and store.

## 2026-11-20: D31. One fixed port per direct endpoint (amends D22)

An ordinary computer's personal endpoint, and a shared computer's first personal one, keep UDP 7341
on the computer's configured link addresses, as D22 says. Every other endpoint is relay only by
default: it binds loopback UDP only and reaches its peers through its network's relays, so they
never learn this computer's addresses. The person may allow direct connections, on their own
computer, for a private membership (an internal network, or a shared computer's later personal
one). That endpoint then binds the configured link addresses on a fixed port of its own, which the
person sets for that membership: never 7341 and never a port another endpoint holds. An external
membership is never direct. D22's reason was that every computer listens in the same place; a port
each person sets breaks that, so a direct membership's port rides with its addresses in that
membership's join code and computer record, which is how its peers learn it. A relay-only
membership's code and record carry no address and no port.

Amended by D34 (2026-12-03): a shared computer's later personal memberships are always direct, on their own port.

## 2026-11-20: D30. One identity per computer per membership (amends D7)

A computer may be in one personal network and up to 8 others; a shared computer, one with no person
at it, may be in several personal networks too. Its 8 count only its memberships other than
personal ones; its personal memberships are not capped, since its owner adds each one at its command
line. They carry rooms, status lines and deliberations only, never app operations, which reach it
only through a private network that works together. Each membership is its own identity. An ordinary
computer's personal network keeps `node.key`; every other membership, and a shared computer's
second and later personal ones, has its own Ed25519 key under `node.key`'s rules, and its own
endpoint and UDP socket, since the transport's endpoint has exactly one id. So no network can link
this computer by its key, and none learns of its other networks. Radio still owns every key and
every endpoint, so nothing is built twice. The existing fleet ops keep working for the personal
network through major 1; a network's own ops are added beside them.

## 2026-11-20: D29. Membership and record announcements travel on one gossip topic per fleet

Each link runs one gossip actor on Radio's `radio-gossip/1` ALPN, admitted only for accepted
members. A fleet's topic id is SHA-256 of `radio fleet topic 1\n` followed by its id's UTF-8
bytes. An in-memory address lookup holds accepted members' stored addresses and removes members
that are removed or blocked; gossip also learns addresses from its neighbours, behind the same gate.
Introductions, removals and leaves are signed membership records on the topic.
Removals and leaves still go directly to every accepted member, as before, and are also broadcast,
so their `delivered` keeps its released meaning and a minor-6 member still hears them; a later major may drop the direct sends. A leave drains the topic for at most two seconds,
only when it has a neighbour.
A computer's own record travels only as a signed announcement of its version and hash, coalesced
to one per ten minutes. Records are fetched on demand after dialing an accepted member or when
an app asks for computer records; the call lists held records at once and fetches in the
background. Link minor 7 speaks gossip; minor 6 still links and hears removals and leaves directly,
but hears introductions and record announcements only after upgrading. From link minor 15 a computer that
missed a signed record gets it from a topic neighbour by catch-up, about a minute after it is back.

Added 2026-12-22: the topic is given at most five computers to dial at a time, counting the
neighbours it has, not every accepted one. Five is how many neighbours gossip keeps. The inviter
goes first, then accepted computers with a stored address in random order, and none of these is
given twice before all of them have been given once. A computer with no stored address only fills a
place left over. While there is no neighbour, each re-join (after 1 second, doubling to 60) gives the
next five. With one to four neighbours, the places left are filled every five minutes, so groups that
formed apart find each other. Accepting a computer, or answering its join, no longer dials it unless
it is picked; a newcomer dials its inviter first.

Also 2026-12-22: iroh-gossip moved from 0.101 to 0.102. In 0.101 a computer whose dial failed once
was not dialed again while Radio ran, unless it connected in first, so an accept, a re-join or a
refill could name it and dial nobody; two computers that each failed to reach the other stayed apart
until one restarted. 0.102 forgets the failed dial, so the next of those dials it. It also dials some
computers itself, on top of the five Radio gives. A computer it was given that has not answered is
tried once more after 10 seconds. While it knows no other computer in the topic, it tries the last
eight it was given and one recent neighbour after 5, 10, 20 and 40 seconds and then each minute. It
also tries computers other members told it of, as 0.101 did, and now again on a timer while it has no
neighbour, or only one or two. Every one of these dials passes the gate. The messages between
computers are the same, and a computer on 0.101 still links.

Added 2026-12-31: one computer may bring in 1 MiB at once on its topic connections, and 64 KiB a second after
that (`src/topic_rate.rs`). One that fills packets with nothing can save up about 10 MiB. Gossip has no limit of
its own and keeps each message for 30 seconds, so a member's computer could fill the memory of every other one.
A fleet of 3,000 whose computers all announce as often as they may says about 1 KiB a second.

- **QUIC holds the sender back, not gossip.** iroh-gossip has no place to look at a message before it keeps
  it. But the gate sees every topic connection first, dialed or accepted. It takes away the room QUIC gives a
  sender as data is read, and gives back once a second what came in, up to the rate.
- **Held back first, not cut off.** Every computer passes a flood on. If too much closed the connection at once, a
  member that stays just under the rate with many computers could make honest ones cut each other off all the time.
- **After 8 MiB given back, a connection is closed.** QUIC tells how many bytes came in packets, not how much
  of a stream was read. So a computer that fills packets with nothing is given room it doesn't need yet. Once the
  open connections of one computer were given more than 8 MiB in all, the one given the most is closed. Honest ones
  get there too, and connect again: after about two minutes of passing a flood on at the full rate, after about two
  hours at the 1 KiB a second of the largest fleet, and after some days with keep-alives only (by reckoning).
- **A stream that is reset closes the connection.** noq-proto 1.3 counts what came in on a stream as read twice
  when the reader refuses the stream and the sender then resets it. That much room comes back by itself, past
  the rate: a member got 120 MB through in five seconds that way. noq-proto 1.6 counts it once. Here the next
  stream on a topic connection is allowed only by the same turn that gives room back, which then looks for a
  reset, so what the extra room brings never reaches gossip. Gossip resets a stream only after the other side
  refused it, so honest computers seldom do. A stream that ends waits up to a second for the next.
- **An older Radio can lose messages to a computer that closed on it.** iroh-gossip 0.102's source says that 0.101 loses
  every later message to a peer that closes a connection which is no neighbour's. Such a close is rare here
  outside a flood, and catch-up brings what was lost.
- **Not a shorter time in the cache.** Memory would still grow with the line's speed, and iroh-gossip wants
  one value on every computer of a topic, which an older Radio wouldn't have.

## 2026-11-20: D28. A deliberation's round can be stepped with the seats that posted

`deliberation_step` (protocol minor 13, additive within major 1) steps an open round with the
seats that have posted, answers its state and posts no room message.
Any seat may call it, even one that has not posted: Radio keeps no convener, and apps post as
their seats, so a seat is the narrowest caller there is.
So one seat's app can end rounds without the others' turns, and can bring a deliberation with
no time box to `deadlock` alone; that stays within the same-user gap, where any local process
can already post as every seat.
A silent seat carries its earlier block for distance but never fresh agreement; a seat that
never posted has no block and maximum distance, as in a step when a time box expires.
The deliberation stays open unless the step gives an agreed or deadlock outcome.
A caller must be a member and a seat; a plain room, a closed or expired deliberation, 50 rounds,
or an open round with no post is refused, and the step changes nothing, except that a box that has
run out is ended and saved first, as by any op that reads the deliberation.

## 2026-11-20: D27. A deliberation's time box can be set once while it is open

Any member may set a time box on an open deliberation convened without one, even if that member
is not a seat. The box counts from when it is set, so the duration the person asks for mid-run
starts then rather than ending the deliberation at once because of time already spent.
A box asked at convene, including `deadlock`, or set later cannot be replaced.
A deliberation with an agreed or deadlock outcome, or an expired box, takes no box.

## 2026-11-16: D26. A deliberation may end on a clock

D25's round steps only when the last seat posts. `deliberation_convene` now takes an optional
`time_box` (protocol minor 11): `15m` or `1h`, as `radio-panels`' `TimeBox` parses it, or `deadlock`,
which like no box means until an outcome. Once the box has run out on an open deliberation, the open
round steps with the seats that posted (if any) and the deliberation takes no more turns; its outcome
is what that step decided, usually `open`. Radio holds no timer: it applies the box when an op reads
or turns the deliberation and saves the end once, so a refused turn can still write that. A round
that can't step is dropped and the deliberation still ends, so the box never fails open. The box
counts on this computer's wall clock (an accepted risk in `SECURITY.md`). A record with no box is
written as before, so a rolled-back daemon can still read it.

## 2026-11-16: D25. A deliberation is a room with a record, and the daemon steps it

Any app convenes a deliberation with `deliberation_convene` (protocol minor 10): a new room, plus a
record in the rooms store beside it holding the seats, the `radio-panels` state, the open round's
blocks and the last round's report. A seat's turn is a room post, so the room reads as the
discussion; the post and the new record are written in one transaction, and a turn that fails writes
nothing. Radio runs no app: a seat's turn comes from whichever registered app lists that member, and
the round steps when the last seat posts, never on a clock, so a seat that never posts holds the
round open. A time limit (`timebox_decision`) is a later slice. A seat is a member, the person
included, named by its member name in the protocol's crew, so seat names must differ across kinds;
they hold only the result's fence-label characters, since the markdown result names each dissenting
seat in a fence label. At most 50 rounds, so a record stays bounded. `deliberation_result` answers
the proposal after the newest round, as `radio-panels` builds and renders it, open or closed.

## 2026-11-14: D24. Files between computers: Radio makes the folder, and a send has its own thread

An app sends a file to itself on another computer with `send` (protocol minor 7, link minor 3), and
takes files in a folder Radio makes for it with `delivery_folder_set`. Radio makes that folder itself,
mode 0700, at a path that must not exist yet, and records it by device and inode, because a folder
the app merely named could be one that means something else to the computer (a folder of launch
agents, say), and a member's file must never land there. Only an installed app may have one; a
start sweep drops the folders of apps no longer installed and the half-written files left by a stop.

Unlike D23's three ops, a `send` does not hold the socket: an app sends often, and a large file on a
slow network takes up to 2 minutes. The serial loop checks the request, then hands the wait to a
thread of its own, at most 4 at once, answered within 135 seconds; `radio-client` waits 150. The
transfer starts only once that thread exists, so a send Radio could not start never reaches the
other computer. Radio keeps the newest 10,000 arrivals per app for `deliveries`.

## 2026-11-13: D23. The daemon listens on its link addresses, and three ops reach other computers

The daemon starts its endpoint when it starts, on this computer's link addresses (D22), and again
whenever an address is added or removed, so it binds only what is configured; with none it doesn't
listen, and the ops that need the link say so. The link's name is the daemon's name, so a daemon
whose name breaks the computer-name rule doesn't listen either, with a plain sentence naming
`--name` (it already couldn't sign its record). The endpoint runs on a one-thread runtime of its own
beside the serial socket loop, so `radio-link` keeps tokio and the daemon stays blocking: it answers
joins, applies the records other computers send, and closes a blocked or removed key's connections.

`join`, `computer_remove` and `leave` (protocol minor 6) wait for the other computers, as the
library's functions do, and the socket answers no other client meanwhile: up to 10 seconds for a
join, and up to 10 seconds per computer that can't be reached for a removal or a leave, capped at
110 seconds, after which the op says the others are still being told and finishes in the
background, unless the daemon stops or a link address changes first. They are a person's rare
steps, so `radio-client` waits up to 2 minutes for them rather than the library growing a second,
queued path. A re-signed record is different: an app re-signs
often, so `resign` answers once the record is stored, and one sender passes on only the newest
record afterwards. A link that fails to start (an address not on any interface yet) is tried again
by the next op that uses the link or its addresses. The join code reaches
the daemon through the socket or the command's standard input only, never an argument or the log.

## 2026-11-13: D22. A computer's own link addresses live in `fleet.db`, on one fixed port

Each computer keeps the addresses its other computers reach it at: at most one IPv4 and one IPv6,
set by the person (`radio link address add`), never found by Radio. The port is fixed, UDP 7341
(unassigned in macOS's `/etc/services`), so an address is only an IP and every computer listens
in the same place. They are kept in `fleet.db`, beside this computer's other own state (the
`local` row), not in `fleet.toml` as D15 first said: the daemon is that file's one writer, a change
is one transaction, and a second settings file would add a format and a dependency for two
values. Leaving a fleet keeps them. A join code carries exactly these addresses; a code made
before any is set carries none, and the new computer's dial then fails at once with a plain
sentence instead of waiting.

Amended by D31 (2026-11-20): 7341 is the personal endpoint's port; another endpoint allowed direct
takes a fixed port of its own.

## 2026-11-13: D21. The link's decoders are tried with generated inputs on every land, and fuzzed outside it

The frame decoder, the three record checks and the join-code parser take bytes from other
computers or from what a person pastes, so the gate also tries them with inputs no one chose:
random and mutated frames in random chunkings, records with one field changed or one rule broken,
mutated record JSON and mutated codes (`crates/radio-link/tests/properties.rs`). Each property runs
256 cases from a fixed seed, so the gate stays repeatable and a failure names the seed and case
that replay it; `RADIO_PROPERTY_SEED` and `RADIO_PROPERTY_CASES` run other or more cases. The
generator is a few lines of the test itself, not a property-testing library, so the crates take no
new dependency for it.

The same code is fuzzed by `cargo-fuzz` targets in `fuzz/`, a workspace of its own with its own
lockfile, never built into a release. Fuzzing needs a nightly toolchain and time, so it runs
outside the gate; the gate checks that the targets build, lint and pass their own tests on stable,
and that every package both lockfiles hold is at the same version, source and checksum, with no
package in the fuzz lockfile that has not passed an intake.

## 2026-11-13: D20. Each computer signs its own record, and apps' sections ride in it unread

Each computer in a fleet keeps one record about itself: its name, its link id, its roles (at most 8
names Radio gives no meaning, but for its own one, D94), the addresses it can be reached at, and one section per app (at most
8, each a string of up to 4 KiB). Only that computer's key signs it, so no other computer can change
what it says about itself. Radio checks the signature and carries an app's section without reading
it: the app on the other computer parses it. Sections are not secret, since every computer in the
fleet holds them.

A computer keeps another's record only when that computer signed it, it names a computer on this
computer's list (pending and blocked ones included) under the name the list has for it, and its
version is newer than the one held; anything else is dropped, so a replay or an older record changes
nothing. A version is the signing time in milliseconds, or one more than the last when the clock
says less, so a computer that loses its database and joins again starts above its old records
unless its clock has gone back past them. Any
accepted computer may carry another's record, since the signature, not the sender, says whose it
is. A record with addresses replaces the ones held for that computer; one without says nothing
about them. Removing a computer drops its record, re-admitting it under a new name drops the old
one, and leaving a fleet drops them all.

An app changes its section with the `resign` op, which may also replace the computer's roles: an
empty section removes it, and a request without one leaves it, so changing roles never drops a
section. The app must be registered, and a change that changes nothing keeps the record and its
version. `computer_records` reads this computer's record and its accepted computers', each with the
asking app's section; a pending or blocked computer's record is kept but shown only once it is
accepted, so an app never acts on a computer the person hasn't let in. A newcomer takes the
records its inviter holds with the rest of the inviter's view, up to 256 KiB of them; the others
reach it when their computers next sign. Until the daemon listens (the direct-address step), a
re-signed record is kept on its own computer and sent from then on.

## 2026-11-13: D19. Computers join through one inviter, and each keeps its own list

A fleet's other computers are *computers* in Radio's code, ops and docs, not *members*, since a
member is already a room's author (D8). A newcomer dials the inviter its code names, on the join
ALPN, at the code's addresses, and sends the code, its name, its own addresses and its signed
consent to that inviter, name and addresses; the inviter checks them, consumes the code and adds the
newcomer in one transaction, answers with its own view (the fleet record, the computers it has
accepted, the keys removed), and sends every accepted computer a signed introduction carrying that
consent, so no other computer can claim to have invited it. The newcomer takes that view whole:
joining through a computer is joining what that computer knows.

Each computer keeps its own list. An introduction from a computer this one trusts adds the newcomer
as accepted; from any other it waits as pending until the person accepts it here. A block is this
computer's alone and is never sent; accepting the computer lifts it. A removal, signed by the
removed computer's inviter or the founding member (while it has not left or been removed), reaches
the removed computer too, which then leaves the fleet; a removal and a leave, the latter signed by
the leaving computer, are tombstones that win over an introduction of the same key whichever arrives
first: a removal that arrives before its introduction is held (at most 64 per signer and 1,024 in
all) until the introduction shows its signer was the inviter. Introductions and removals carry their
signer's counter, so a repeated one is dropped, a record that would change nothing is not kept, and
a computer makes, and accepts from each other computer, at most 3 introductions in 24 hours. Nothing
lifts a tombstone: a removed computer comes back only with a new key. A record a computer missed
while it was off is not sent again.

All of this is built in `radio-link` and proven between computers on loopback. The daemon starts no
endpoint until the direct-address step, so its socket gains only the ops that need none (list,
accept, block, trust); joining, removing and leaving become ops in that step, when Radio first
listens.

## 2026-11-13: D18. A fleet starts on one computer, and its recovery key leaves through a file

`fleet_init` makes the fleet record on the computer that runs it, its founding member: a random
id, a name, a version, the founder's and a recovery key's public halves, and no relays yet (D15),
signed by the founder's link key. A newer record is accepted only from the founder, which may
change the name and the release key, or from the recovery key, which may name a new founding
member or re-pin the release key, and nothing else (D76 lifts that); the recovery key itself never changes. Records
are ordered by an epoch, then a version: only the recovery key starts a new epoch, so a stolen
founder key can't sign a version so high that the recovery key could never follow it. The
recovery key's secret is written once to `~/.config/radio/recovery.key` (0600, left out of Time
Machine) rather than put in the op's answer, so it doesn't land in a terminal's or an agent's
transcript; the person moves it into a password manager and deletes the file.
The founder may also change the record's admitters, moderators and links; recovery may not.

Join codes are Radio's own format, `rj1.` and four dot-separated parts (the fleet, the inviter, a
256-bit secret and the addresses to dial), so no app's name is in them. Radio stores only each
secret's SHA-256 in `fleet.db`, compares it in constant time, and consumes a code in one
transaction, so two newcomers racing one code can't both use it.

## 2026-11-13: D17. The log says what happened, never what was said

`radio.log` (the daemon's stderr under launchd) gets one line per lifecycle event (start with the
version, protocol and the computer's name; bind; a failed start; stop on SIGTERM or SIGINT, after the
request in hand but never more than 2 seconds, so the installer's stop never times out on a stalled
client; an install, an upgrade, an install that kept the running version, a client removed, a failed
install or uninstall) and one per answer that is not ok, as its op and fixed phrase. A line is `<UTC time> <source> <event>` and `key=value` fields, each
text value escaped onto one line. It never holds a body, a title, a status line, a member's name or
any other text a client sent, and an op it doesn't know is `unknown`, so what apps say stays out of
it and a client can't forge extra lines; the computer's name is the one personal detail. Successful
requests write nothing (unless the answer couldn't be delivered), so a busy Radio's log stays short;
the log starts over past 1 MiB rather than rotating, because launchd holds its file open, and only
when the daemon's stderr is `radio.log` itself. The install creates the log (0600) before it starts
the daemon; the installer's own lines append and never create it, so a refusal before anything is
written leaves no log, and a first install that fails after that keeps it, with the daemon's lines
saying why. The lines are for people: they are not part of the contract and may change in any release.

## 2026-11-12: D16. Every op is also a command, and the socket stays the contract

Each op is a `radio` subcommand (minor 0's `hello`, `register`, `room create`, `rooms`, `post`, `read`,
and `line list|set|clear` for status lines, since `status` is the install status; then `id`, and each
later op with the minor that adds it), so
a shell script or an app in any language can use Radio by running the binary it bundles. A command
sends exactly its op's request through `radio-client` and prints the answer line as it arrived. It
adds no op, field or answer phrase, so it can't drift from `CONTRACT.md`: what it checks itself is
only what it must to build a request (argument shape, a member's kind by the daemon's own rule) and a
body too big for any request; everything else is the daemon's to answer. Exit codes split ok (0),
refused (3), failed (1) and a bad argument (2). There is no waiting or streaming command: a caller
reads with `--since` again.

## 2026-11-12: D15. The first link is direct only, and delivers files into a folder the app gets from Radio

The link between computers is built direct first: each computer binds only local addresses the user
configured, on one fixed UDP port, and dials only addresses the user configured or a join code
carried. There is no relay, no address lookup and no port mapping, so it works where the computers
already reach each other, on one network or over a VPN the user runs. Relays and finding computers
on a network by themselves come later, unchanged in design, as their own steps.

Its first use is files: an app hands its Radio a file for an app on another of the person's
computers, and the receiving Radio writes it into a folder that Radio itself made for that app,
never anywhere else. A send that can't reach its peer fails within the dial's 5 seconds; Radio holds nothing to send
again, so the sending app keeps what it needs. Handing an app's message to its handler comes after.

The fleet record, members, codes and deliveries live in `fleet.db`, the daemon its one writer, so
every change is one transaction; `fleet.toml` holds only this computer's own settings (superseded by
D22: no `fleet.toml` is written). The threat model's § *The link* holds the rules and the numbers
each step tests.

## 2026-11-12: D14. Releases are built on a maintainer's Mac, signed ad hoc, and ship inside apps

A tag's release carries one `radio` binary per Mac architecture (arm64 and x86_64), each in a
`.tar.gz` with the licence, plus a `SHA256SUMS` file. `scripts/release.sh <tag>` builds them from a
clean copy of the tag, never the working tree, with the build's folder names remapped, and refuses a
binary that still holds a folder or account name of the Mac that built it, or a private term (D3);
`--publish` uploads them with `gh` and downloads them again to compare. The repo runs no Actions, so a
maintainer runs it. Since 2026-12-01 the account name is checked only when it has five or more
characters, the same cut as the private terms: a shorter one turns up inside ordinary words, so it is
not checked at all (`.ai/SECURITY.md` names the gap). Since 2026-12-22 the archives' own metadata is
fixed (entry order, owners, the tag commit's time, an empty gzip header), so the same binaries
pack to the same `SHA256SUMS` with the same `tar` and `gzip`; the README says what a rebuild needs to match a release.
The release notes name the macOS, Xcode, linker, SDK and Rust versions behind the binaries, so a rebuild
can use the same ones. They are versions only, and the release still holds exactly three files.

The binaries are signed ad hoc and not notarised. Radio is meant to ship inside an app, and
notarisation needs every executable in it signed with a Developer ID, the hardened runtime and a
secure timestamp, so an app re-signs its copy with its own identity anyway, and the app's ticket then
covers it. A copy downloaded on its own in a browser is quarantined, and macOS should then refuse
it, since an ad hoc binary can't be notarised; notarising the bare binary would need a Developer ID
this repo doesn't have. `.ai/PROJECT.md` § Signing has the details and how each was checked.

## 2026-11-12: D13. One README, plain first (replaces D11's second document)

The app makers' guide moved into `README.md`, and `docs/` is gone. The README reads in this order:
what Radio does, where it helps, the gap it fills, how it's used, building an app in plain steps,
then *For app developers* (bundling, installing, the socket with a worked client, errors,
versions), where it stands, and working on Radio itself. Everything above *For app developers*
stays in plain words with no code, so the plain reader still has a plain page; the gap comes before
the how, so a reader learns why Radio exists before how to use it. D11's other rules stand: the
exact rules stay in `CONTRACT.md`, and a contract change updates `CONTRACT.md`, `radio-client` and
the README's developer section together.

## 2026-11-12: D12. The name is Radio, and what talks through it are agents

The project is **Radio**, with no article, in prose as in headings. What uses it are **agents**:
the umbrella word for whatever an app calls its AI (an assistant, a chatbot, a copilot, a bot, an AI
session someone works in, a program that does work on its own), and the word the open protocols in
this space use. The README lists those names the first time it uses the word, so a reader who knows
only one of them finds it. Code strings and crate descriptions said "the Radio" at first, among them the
client's `the Radio did not answer`, which apps may match on; they changed in code after `v0.1.0`,
together with the README's developer section, which names the old words.

## 2026-11-12: D11. Two audiences, two documents

`README.md` says what Radio is, where it helps, how it's used and the gap it fills, in plain
words, for someone who will never read code; it ends with a pointer for people working on the
Radio. What an app maker needs (bundling, installing, the socket, a worked client, the errors) is
`docs/app-developers.md`, and the exact rules stay in `CONTRACT.md`. One document per audience keeps
each one short, and keeps the plain one plain. A change to the contract updates `CONTRACT.md`,
`radio-client` and the guide together. The README's comparison with other open tools is dated and
says "when we looked": re-check it before changing it.

## 2026-11-12: D10. The deliberation protocol comes in as a copy, its author field renamed

The protocol crate, `radio-panels`, was first written in another public repo. It came in as one new
commit (from that repo's `d2c2871a309734e6a6b26f1b57e9a98c41e31f86`), not with its history, because that
history and its test data used words D3 keeps out of this repo. The one such word in the protocol
itself, the field that names a dissent's author, became `member` in the type, the serialized result
and the fixtures (a few fixture sentences that used the same word too); the rendered markdown never
named the field and is unchanged, and nothing else in the protocol changed. `tests/rename.rs` holds the proof: each
fixture's digest, taken from the earlier copy with that word masked, matches this copy with `member`
masked at the recorded places, so the other bytes are the earlier copy's; the manifest is the root of
trust, so a reviewer checks it against the earlier copy once. The reference probes' own note names a
commit of the earlier reference, which still emits the old field name. A client that kept results
under the old field name maps them itself. The first tag, `v0.1.0`, carries the crate; apps pin it
exactly (D4).

## 2026-11-12: D9. Install records are checked, never trusted, and an older store comes in by name

- **Paths come from versions.** `install.json` names the installed version, its SHA-256 and its
  path, but the path is only compared with the one derived from the version; a record that does not
  check out, or whose binary is missing or changed, counts as nothing installed, so the next install
  repairs it instead of failing on every app start.
- **An older rooms store moves in only when an app names it** (`--rooms <path>`), so no app's path
  lives in the code (D3). It is read, never written; only stores at schema version 1 or 2 are taken,
  so a store that grew its own later migrations is never misread as this one's. It comes in once per
  path (the `imports` table, written in the same transaction as the rows); a room that already exists
  here keeps its title and gets the older store's messages after its own. Rows this store's rules
  refuse are counted and left out.
- **The import is the one write outside the daemon,** and it is safe: it runs under the install
  lock, in one transaction, and SQLite's lock orders it with the daemon's own writes; the daemon keeps
  no rows in memory.
- **A failed upgrade puts the stores back too.** A newer daemon may migrate `rooms.db` and `fleet.db`
  before it answers, and an older build refuses either store once it is newer, so the installer
  snapshots both once the older daemon has stopped. If the newer one fails, `rooms.db` is restored;
  `fleet.db` is restored only when its schema moved (or its version can't be read), because its signed counters and removals must
  not go back while other computers hold them. A store that was not there before is removed. A
  release that adds a store migration bumps the version.
- **App names are lowercase,** so two spellings never share one client record on a case-insensitive
  disk. A failed install records no client; the app runs the install again.
- **The source of an import** must belong to this user and be writable by no one else, and so must
  its folders and any `-wal`, `-shm` and `-journal` beside it, since SQLite opens those too and reopens the file
  by its path. SQLite may create `-wal` and `-shm` when it opens a WAL file; nothing writes the store
  itself.
  Its version-1 status lines read as set by the person at the computer, as this store's own second
  migration defaulted them.
- **A test can never load a real launch agent:** the real `launchctl` is used only for the account's
  own HOME; any other HOME must name a stand-in in `RADIO_LAUNCHCTL`.

## 2026-11-11: D8. Member kinds are data

An author is a kind and a name. The daemon knows one kind, `human`, the person at the computer, who is
always a member; every other kind is a word an app registers with its members, stored and compared but
never interpreted. So no app's vocabulary lives in the code (D3), and a rooms store written under
another app's fixed words keeps its rows when it moves here: the store's third migration rebuilds its
tables with the generic kind check.

## 2026-11-10: D7. Radio owns each computer's one link and identity

One identity per computer, held by Radio, and the link to other computers is built here from now
on, so nothing is built twice.

Amended by D30 (2026-11-20): one identity per computer per membership.

## 2026-11-10: D6. The daemon installs itself

`radio install --app <name> --app-version <v> --handler <path>` holds the one install logic every app
calls: an exclusive install lock, newer wins, a failed upgrade rolls back to the version before it,
one record per client app, and uninstalling the last app keeps the user's data. Removing any one app
leaves the others working.

## 2026-11-10: D5. Every read goes through the socket

The rooms store is the daemon's private file. Two apps at different versions can't safely share a
file whose reader refuses any schema but its own.

## 2026-11-10: D4. Socket versioning

A `"v"` on every request, a `hello` that names what the daemon serves, additive minors, the current and
previous majors served side by side, newer-wins install, and semver tags that apps pin exactly. One
rule every client can test against (`CONTRACT.md`).

## 2026-11-10: D3. The repo names no app and holds no one's data

Apps are clients registered by name, in data. Code, docs, tests and commit messages name no app and no
person, and tests use invented people and apps. `scripts/term-check.sh` enforces it with a list kept
outside the repo.

## 2026-11-10: D2. Public, MIT, under awna-ai

The repo is `awna-ai/radio`, public and MIT, and the launch agent's label is `ai.awna.radio`. A shared
component belongs to the vendor's namespace, and a public repo lets public apps build against it.

## 2026-11-10: D1. The name

The shared core is **Radio**: the per-computer process that carries the link between computers,
plus rooms, the deliberation protocol and seats.
