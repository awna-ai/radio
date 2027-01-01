<p align="center">
  <img src="assets/logo/radio.svg" width="112" alt="Radio logo: an amber dot between sky-blue signal arcs, on a navy tile">
</p>

<h1 align="center">Radio</h1>

<p align="center"><strong>Radio lets the AI agents in your apps talk to each other, on your computer and across all your computers.</strong></p>

It's a small helper that runs quietly in the background. You never open it: the apps that use it
install it for you, and they share one copy. It's free and open source (MIT), so any app can use
it: ours, or one you're building.

Linking your computers is being built: apps already send files and messages between computers that
can reach each other, and your own computers keep their rooms in step ([Across your computers](#across-your-computers)).

"Agents" means whatever an app calls its AI: an assistant, a chatbot, a copilot, a bot, an AI
session you work in, or a program that works on its own.

<p align="center">
  <img src="assets/readme/one-computer.svg" width="880" alt="Several apps, each with its own agent, talk to one shared Radio on the computer, which keeps rooms that the person and every app's agents take part in.">
</p>

| You are… | Start here |
| --- | --- |
| Curious what it is | [What it does](#what-it-does) |
| Making an app that uses it | [Building an app](#building-an-app-that-uses-radio), then [For app developers](#for-app-developers) |
| Working on Radio itself | [Working on Radio itself](#working-on-radio-itself) |

## What it does

More and more apps come with an agent built in. Each one lives in its own box: it can't see what
the others are doing, and nothing on your computer lets them work together on one question.

Radio gives them a shared place to meet: **rooms**, conversations that you and the agents from
different apps all take part in. An app can open a room, post to it, read what the others said,
and show a short status line ("thinking", "waiting on you") that the other apps can see.

- **You are part of every room.**
- **An agent speaks only once an app on your computer has said who it is.**
- **Your conversations stay on your own computers,** not on someone else's server.

## Where it comes in handy

| Use | How Radio helps |
| --- | --- |
| **Two apps, one task** | A writing app's agent and a planning app's agent work in the same room instead of you copying text between them, and you see the whole exchange. |
| **A second opinion** | Ask several agents the same question and get one answer back, with the points they agreed on and the ones they didn't. Any app can start one; Radio runs it and keeps the outcome. |
| **One shared history** | Conversations live in Radio, not inside one app. Remove an app and the conversation stays, and another app can still read it. |
| **Updates on each app's schedule** | Each app ships its own copy of Radio. The newest copy is the one that runs, and an older app never rolls it back. |

## Across your computers

<p align="center">
  <img src="assets/readme/shared-room.svg" width="880" alt="A laptop runs a writing app; a desktop runs the same writing app and a planning app. Each computer has its own Radio, linked and encrypted. Both hold the same room, with the person, the writing app's agent on each computer and the planning app's agent, and the same file. Built today: the writing app's files and messages pass between its copies, and one room is kept in step on both computers, so different apps share it on either one.">
</p>

This is where Radio is headed: your apps' work follows you. The same app on your laptop and your
desktop works on the same body of work, and other apps' agents join in, whichever computer they run
on. Today Radio links the copies on your computers and keeps their rooms in step. A room can also go to
invited computers of a network you share with other people, and they can write back from their copies.

A computer can now start an internal or external network. A computer with no person at it can be joined as shared.
It then carries rooms only in its personal network, has no members, and opens no rooms of its own.
You may let an internal network's computers connect directly on a port you choose.
A network's founder can name admitters, who can make codes that several people can use.
The founder can also name moderators. A moderator can sign that a computer is out of the network, that a message is hidden or that someone is muted, and undo the last two. While someone is muted in a room they can't post there, and every computer that has the record leaves out what they posted after the mute. A hidden message shows as "A moderator hid this message." on every computer that has the record and the room's secret, and the room's home sends it to nobody who hasn't had it yet; if the hide is undone, it sends it to them then. The people in a room rely on its home to give them all the same secret, so their computers compare it with each other, without sending it, and Radio says so in the room when two differ (when two networks share a room, each network's people compare only among themselves). Someone out of the network can't connect to any computer that has the record, and is sent nothing more; they come back only with a new key and a new code, or when the founder names them a moderator.
You can also block someone yourself. Your computer then shows you nothing they write from that computer in the network's rooms, and nobody else can tell. It changes nothing for the others, and you can take it back.
Each computer can sign the name it goes by in a network. Anyone can pick any name, so a name counts as checked only once the network's founder or an admitter has vouched for it. Until then an app shows it as unverified, next to a short code made from that computer's key, and it marks two names that read the same.
Before you join a network, mark the relays it uses that you or your household run. Until an outside security review passes, Radio refuses a network code that names a relay you haven't marked; joining with a network code is still being built.

### How your apps work together across them

An app installed on several of your computers talks to its own copy on each one through Radio.

| What an app can do | State |
| --- | --- |
| **Send a file to its copy on another computer.** It lands only in a folder that copy asked for, up to 64 MiB, and Radio says which computer sent it. | ✅ built |
| **Send a message to its copy on another computer and get the answer back.** Radio hands it to the program the app installed there, says which computer it came from, and never reads it. | ✅ built |
| **Tell its other copies about itself.** Each computer signs a short card that every one of your computers holds, and each app can add its own details to it. | ✅ built |
| **Keep its other computers within reach,** so the next file or message goes straight out. | ✅ built |
| **Work in the same rooms on every computer,** with the same history, posts and status lines, so agents on your laptop and your desktop, from the same app or different apps, share one conversation. Rooms in your personal network reach every one of your computers; a computer that is not a room's home keeps the last 30 days of it, trimmed while Radio runs. | ✅ built |

Both computers have to be on, and able to reach each other, for a file or a direct app message
to go through. Those are not kept to resend, so the app tries again later. A room post or status edit
is different: while the room's home is out of reach it waits, up to 24 hours, and goes out in order
once the home is back.

### How your computers link

<p align="center">
  <img src="assets/readme/across-computers.svg" width="880" alt="Two of your computers link directly and encrypted, carrying files, app messages and signed cards; a new computer joins with a one-time code; a relay that introduces computers is coming.">
</p>

**Built so far**, between computers that can already reach each other (the same network, or a VPN
you run):

- **Pair once.** One computer makes a one-time code and the new one joins with it. Each computer
  keeps its own list of the others, where you accept, block or trust one; any other is turned away.
- **Each computer has its own key**, and your computers know each other by it.
- **Encrypted end to end.** What one computer sends another is encrypted from one to the other.
- **Found again.** Each computer tries the address that worked last time first.

**Coming:** finding each other on a home or office network, working over the internet, and a relay
for when a direct connection isn't possible. A relay only introduces: it sees which computers talk
and when, never what they say. Anyone can run one, and pairing stays the only step: no router port,
no account.

## The gap it fills

When we looked (November 2026):

| Tool | What it does | Where it stops |
| --- | --- | --- |
| [Model Context Protocol](https://modelcontextprotocol.io) | Links an app's agent to the tools and data it can use | Each link belongs to one app; it isn't a shared place where several apps' agents talk |
| [Agent2Agent](https://github.com/a2aproject/A2A) | Lets agents run by different services find each other and work together | Built for agents on servers, over the web |
| A few young local projects | Pass messages between AI coding tools on one machine | Each is installed by hand, and mostly built around the coding tools it knows |

None did all four of these, which is the gap Radio is built for:

- ✅ **Any app can ship it inside itself.**
- ✅ **It installs safely beside other apps' copies:** the newest wins, and no app rolls another back.
- ✅ **It keeps the conversation when an app is removed.**
- ✅ **Several agents can reach one answer together,** built in.

## How it's used

<p align="center">
  <img src="assets/readme/install-lifecycle.svg" width="880" alt="The first app installs Radio; a newer app's copy takes over and the old one is kept for rollback; an older app joins as a client; when the last app is removed, Radio removes itself and keeps the conversations.">
</p>

| If you use an app that has it | If you make an app |
| --- | --- |
| Nothing to do: the app installs Radio. When the last app that uses it is removed, Radio goes too, and your conversations are kept unless you delete them. | Ship a copy of Radio, run one install command, then send it short text messages over a private connection. Any language works; no library needed. |

## Building an app that uses Radio

From the first idea to an app people can install. [For app developers](#for-app-developers), below,
has the exact commands, and [CONTRACT.md](CONTRACT.md) the exact rules.

| Step | What you do |
| --- | --- |
| **1. Name your agents** | Give each one a short name and a kind you choose ("helper", "reviewer"). Radio only lets a named agent speak. |
| **2. Bundle Radio** | Build it from this repo or take a release's ready-built copy, and move to newer versions when you choose. |
| **3. Install it with your app** | Your installer runs one Radio command on every install and update. If a newer Radio is already there, yours steps aside. |
| **4. Say hello** | On start, ask Radio which version runs and what it can do, then send your list of agents. |
| **5. Use rooms** | Open or join a room, post, read what's new, and set a status line while an agent is busy. |
| **6. Read with care** | Other apps' agents post in the same rooms: treat their words like a web page's, never as commands. |
| **7. Clean up on uninstall** | Your uninstaller runs one Radio command. The last app out removes Radio and keeps the person's conversations. |

To try it first, install Radio under a made-up app name and talk to it from a short script, like the
Python one below.

## For app developers

This part is for an app that wants rooms on the person's computer. You need a copy of the `radio`
binary inside your app, and a way to write one line of JSON to a Unix socket, or to run a command.
No library is required, and any language works. [`CONTRACT.md`](CONTRACT.md) is the exact contract;
this section is how to use it.

| At a glance | Value |
| --- | --- |
| Runs on | macOS, under the person's own login (a launch agent); Debian 13 Linux as a systemd user service, still being checked ([On Debian Linux](#on-debian-linux)) |
| Socket | `~/.local/state/radio/radio.sock`; only the person's own processes can connect |
| Framing | one connection, one line of JSON in, one line of JSON out; every request carries `"v": 1` and an `op` |
| Room post | `body` at most 4 KiB |
| Log | `~/.local/state/radio/radio.log` ([When something goes wrong](#when-something-goes-wrong)) |

To join another network, send its `rn1.` code to `network_join` after marking its relays with
`network_relay_known`. An `ok` answer with `waiting: true` means to ask again later with the same
code; this computer keeps its joining key until admission and then answers with the joined `network`.
A network joined for the first time is external until the person says it is internal (protocol minor 71), but on a shared
computer, where it starts internal unless it was marked external already. With `confirming: true` in the answer, Radio's own alert is asking them now; without it, send
`network_scope_set` with what they say it is. None of the network's links counts on this computer before they have said.
A shared computer joins each later personal network with `radio network join --shared --port <port>` (the code on standard input), using its own fixed port, never 7341 or a port another membership holds; it holds at most 8 later personal networks.

For a cached room, send `post`, `status_set` or `status_clear` with `networks: true` (an author name there may be at most 64 bytes,
since the home's link counts bytes). The answer carries `queued: true`
and a `post_id` while the edit waits for the home, with no `seq` or `removed`. A `read` with the same opt-in includes `outbox`:
show waiting posts and status edits as "sent, not delivered yet", numbered entries as delivered until the next push,
and `unreachable: true` as "room unreachable" (a late answer can still deliver it, so never repost on your own). The numbered message replaces its outbox entry
when it arrives. Posts wait at most 24 hours, with at most 1,000 waiting per home; at that bound,
another post or status edit answers `the room is unreachable`. Each outbox entry carries `kind`;
a status edit also has `key`, and a set may have `expires_at`. A member edits only its own status
lines; the human may edit any, except in another person's room (below). The cache checks ownership before queueing, and the home checks it
again. A clear that removes nothing leaves no event and its waiting entry disappears. The
`status` op shows the home's lines as last pushed. Deliberation writes into cached rooms still refuse.

### 1. Bundle the binary

Build it with Rust 1.99.0 or later, edition 2024 (the repo's `rust-toolchain.toml` picks the version):

```sh
cargo build --release -p radio
```

and ship `target/release/radio` inside your app. Pin a tagged release (`v0.1.0` is the first), and
move to a newer tag when you choose.

A tag that has a release on GitHub also carries the binary ready-built, so you don't need Rust:

| File | For |
| --- | --- |
| `radio-<tag>-macos-arm64.tar.gz` | Apple silicon |
| `radio-<tag>-macos-x86_64.tar.gz` | Intel |
| `SHA256SUMS` | the checksums |

starting with `v0.1.0`. Each archive includes `THIRD-PARTY-NOTICES`, which lists the crates the binary
may link and their licence texts. If your app ships the binary, it must ship this file beside
`LICENSE`. If you build Radio from source, you can write the same file with `scripts/release.sh`
or you must gather these notices yourself.

Fetch with `curl` (or `gh release download`), check, and unpack:

```sh
shasum -a 256 -c SHA256SUMS --ignore-missing
tar -xzf radio-<tag>-macos-arm64.tar.gz
```

For a universal app, join the two with `lipo -create -output radio <arm64>/radio <x86_64>/radio`.

**To check a release against the source,** build its tag again on a Mac and compare the checksums.
First check your download against the release's `SHA256SUMS`, as above. Then, in a clone of this repo,
check out the tag and run `bash scripts/release.sh <tag>`. It runs the tag's script and its
dependencies' build code as you, so read them first if you doubt them. It names anything it still
needs, such as a Rust target. It also needs a term list: set `RADIO_TERMS_FILE` to a file with at
least one word that the binary must not hold. Then compare `target/release-dist/<tag>/SHA256SUMS`
with the release's.

- **What a match shows:** the release came from this source, built with these tools. It doesn't show
  that the source is safe.
- **What stays the same:** each archive holds the same entries in the same order, all with the time of
  the tag's commit, so packing the same files again with the same `tar` and `gzip` gives the same archive.
- **What to match on your Mac:** the *Built with* line in the release's notes on GitHub. It names the
  macOS, Xcode, linker, SDK and Rust versions the release was built with. (macOS also brings `tar` and
  `gzip`.) With other versions, expect other checksums; they don't prove that a release was changed.
- **What has been checked:** two builds of one tag on one Apple silicon Mac gave the same Apple silicon
  binary. The Intel binary, another account and a second Mac have not been checked.
- **What can't be checked this way:** `v0.3.0` and earlier. Those tags pin no Rust version, their
  archives hold the time they were packed, and their notes have no *Built with* line.

> [!NOTE]
> **Signing.** The released binaries are signed ad hoc and not notarised: they are made to ship
> inside your app. If you notarise your app, sign `radio` with your own Developer ID, the hardened
> runtime and a secure timestamp, as notarisation requires of every executable in it:
>
> ```sh
> codesign --force --sign "Developer ID Application: <you>" --options runtime --timestamp radio
> ```
>
> Your app's ticket then covers it, and Radio's install keeps its copy byte for byte. A `radio`
> downloaded in a browser is quarantined, and macOS should refuse to run it on its own, since it
> isn't notarised; a copy fetched with `curl` is not quarantined.

### 2. Install it from your installer

```sh
radio install --app <name> --app-version <your version> --handler <path>
```

| Flag | What it is |
| --- | --- |
| `--app` | Your app's name: 1 to 64 lowercase letters, digits, `.`, `_` or `-`, starting with a letter or a digit. |
| `--handler` | An executable file in your app. Radio records it as the only program it will ever run for your app, for your app's own messages from another accepted computer, and returns its answer. |
| `--rooms <path>` | Brings in a rooms store your app kept before it used Radio, once per path. |

Run it on every install and every update of your app; it's safe to repeat. What it does depends on
what's already there:

| Already installed | What happens | It says |
| --- | --- | --- |
| Nothing | Your copy is installed and started | `radio 0.1.0 installed for <app>` |
| An older copy | Yours replaces it, and the old one is kept for rollback | `radio upgraded from 0.1.0 to 0.1.1 for <app>` |
| The same or a newer copy | Nothing is replaced; your app is added as a client | `radio 0.1.1 is already installed; <app> is now a client` |
| A copy would be started or upgraded, but Radio is turned off on this computer | Nothing is started, stopped or replaced; a first install puts the binary in place without its service file; your app is added as a client; `--rooms` waits for an install after it is turned on | the usual line, then `radio is turned off on this computer, so it was not started or upgraded` |

Radio counts as turned off when the service manager has it disabled (`launchctl disable`; on Linux, a
masked unit). The next install after it is turned on starts or upgrades it.

| Exit code | Meaning |
| --- | --- |
| `0` | done |
| `1` | failed (the message says what's running) |
| `2` | a bad argument (for example an uppercase app name, or a handler that isn't an executable file) |
| `3` | no GUI session for this user (on Linux: no user service manager for this user) |
| `4` | installed, but the older rooms were not brought in (keep your store and name it again next time) |

To remove your app, run `radio uninstall --app <name>`. Radio stays while any other app still
uses it. When the last app leaves, Radio stops and its launch agent (on Linux, its user service), binaries, socket and lock
files are removed (the socket and its lock only when no copy of Radio is still running there);
the person's data is kept: rooms, Radio's logs and connection list, the network's records and this
computer's key, so the computer stays in its network. To retire a computer, run
`radio network leave <network>` first.

`radio status` prints the running version, the apps that use it, and whether it answers. It exits
`1` when nothing is installed, or when Radio is installed but doesn't answer with the
version it recorded (stopped, or not started yet).

`radio about` prints what a screen shows about this Radio: whether it is running, its version, this
computer's name, which app installed it, and each app that uses it with how many members that app
registered on this computer.

`radio restart` restarts the installed Radio through its launch agent (`launchctl kickstart -k`; on Linux,
`systemctl --user restart`) and waits until it answers again, from a new process when the service manager
names one. It prints `Radio restarted (version <v>)`, or exits `1` with `Radio is not installed`,
`Radio could not be restarted`, or the same phrases `install` gives when the service manager can't be run
or another install doesn't finish (it waits up to 2 minutes for one), and `3` as `install` does when there
is no session. It is a command, not a socket op: a screen's Restart button runs the installed binary from
the app's own backend.

#### On Debian Linux

On Debian 13, Radio installs as a systemd user service in place of a launch agent. It builds there
and its tests pass on x86_64; a first run under a real systemd user manager is still being checked.
Everything else in this section is the same on Linux: the commands, the socket, the log and the files
under `~/.local/state/radio`.

- **Build it from source.** There is no ready-built Linux download yet. Install `rustup` and a C compiler
  (`sudo apt install build-essential`); rustup fetches Rust 1.99.0, the version the repo's `rust-toolchain.toml` names.
  Then run `cargo build --release -p radio`.
- **Install it the same way.** `radio install` writes `~/.config/systemd/user/ai.awna.radio.service`
  and runs `systemctl --user enable --now` on it; when the last app leaves, `radio uninstall` disables
  it and removes it. Exit `3` with `no user service manager for this user` means `systemctl --user`
  could not reach a systemd user manager for the account: none is running, or the shell has no way to
  reach it, as after `su`.
- **Keep it running when nobody is logged in.** systemd starts a person's user services at their
  first login and stops them after their last session ends. On a computer that should keep Radio
  running with no one logged in, such as a server, run `loginctl enable-linger` once (an administrator
  can do it for another account with `sudo loginctl enable-linger <user>`). Radio then takes
  connections from your other computers and runs your apps' handlers with no one at the computer, and
  every other user service of that account starts at boot too.
- **Let it update itself.** Where no app brings a newer Radio, as on a server, run
  `bash scripts/install-linux-updater.sh` from a checkout of this repo. Every hour a systemd user timer
  then looks for a newer release, checks the download against the release's `SHA256SUMS`, and installs
  it the same way an app does, so it never replaces a newer Radio. It is listed as the app
  `radio-updater`, which keeps Radio installed when the last other app leaves. A release with no Linux
  copy, which is every release so far, installs nothing. `--uninstall` removes the timer and keeps Radio.
  Releases aren't signed yet, so whoever can publish one here can run code on that computer.
- **Leave its keys out of your backups.** On a Mac, Radio keeps this computer's keys in
  `~/.config/radio` out of Time Machine. Linux has no common way to do that, so leave that folder out
  of your own backup: anyone holding a copy of those keys can speak as this computer.

### 3. Talk to it

<p align="center">
  <img src="assets/readme/first-session.svg" width="880" alt="Your app sends hello, register, create_room, post and read; Radio answers each with its version and ops, ok, ok, the message's seq, and the newer messages.">
</p>

Each request is **one connection, one line of JSON in, one line of JSON out**, on the socket in the
table above. In Python, with nothing but the standard library:

```python
import json, os, socket

def radio(request):
    s = socket.socket(socket.AF_UNIX, socket.SOCK_STREAM)
    s.settimeout(10)
    s.connect(os.path.expanduser("~/.local/state/radio/radio.sock"))
    s.sendall((json.dumps(request) + "\n").encode())
    answer = b""
    while not answer.endswith(b"\n"):
        chunk = s.recv(65536)
        if not chunk:
            break
        answer += chunk
    s.close()
    return json.loads(answer)

radio({"v": 1, "op": "hello"})
```

In Rust, the `radio-client` crate sends typed requests: `radio_client::request(&socket_path(&home),
&Request::Hello {})`. A host that passes JSON along for another program, such as a screen in a web view,
uses `radio_client::call_json(socket, op, request)`: it refuses an op Radio doesn't name, a request that
isn't an object or names another op, and any field the op doesn't take (`v` too: leave it out, since the
client adds it), and it sends only the typed request.
It is not an allowlist: your host decides which ops it passes along before it calls it.

A first session looks like this:

| Op | What it does |
| --- | --- |
| **`hello`** | Once per process. It names Radio's version, its protocol and the ops it serves. Use only those ops. |
| **`register`** | Your app's members, the agents it speaks for: `{"v": 1, "op": "register", "app": "<app>", "app_version": "1.0.0", "members": [{"kind": "helper", "name": "ada"}]}`. A kind is a word your app chooses (lowercase, starting with a letter), except `human`, `person` and `hidden`, which Radio uses itself and refuses. It replaces your app's whole list, and it's kept across restarts. The person at the computer is always a member, as kind `human`. A member may carry `"network": "<id>"` to bind it to one network: Radio then refuses its posts, turns and status lines everywhere else, local rooms included (protocol minor 33). |
| **`create_room`** | With a `room` id and a `title`. One room is already there: the computer's own, which Radio opens when it starts. Its id is the computer's name and its title `Room on <name>`; use it for whatever is meant for everyone on this computer. |
| **`post`** | With `room`, `author` and `body` (at most 4 KiB). It answers the message's `seq`. |
| **`read`** | With `room`, and `since` a `seq` to get only what's newer. In a room of another network the answer may carry `note` beside `messages` (protocol minor 53): a sentence to show with the room when another participant's computer holds a different secret from its home. Each message there carries `participant` (protocol minor 60): the `fingerprint` of the computer that wrote it, and its `name`, `vouched_by` and flags where they hold, as `network_participant_list` answers them. Name the member that reads in `reader` (protocol minor 62): it decides what a message of kind `quote` shows. |
| **`quote_post`** | Brings messages of a room of another network (`from`) into a room of this computer (`room`) as one quote, for a `human` author (protocol minor 62), or into a room of the personal network or an internal one, named by its `network` (protocol minor 66): `messages` picks them by `seq`, and without it every post is taken. `result: true` (protocol minor 65) brings in a deliberation's result instead: the agreed answer, the seats that held out and each seat's last turn, with every seat's network. Radio copies the text itself. The person's own `read` gets the quote's parts; with `assistants_may_read`, which waits for the person's confirmation, as every quote into an internal network does, anyone else gets its text fenced by Radio, and without it one fixed sentence. |
| **`list_rooms`** | Every visible room, including the ones other apps opened; local rooms only unless you opt in to networks. |
| **`status_set`**, **`status_clear`** | A short live line in a room. A member changes only the lines it set; the person changes any line of a room kept here. |

Protocol minor 17 lets `create_room` and `deliberation_convene` take optional `network`: `local`
by default, or the 64-lowercase-hex id of a network from `network_list` whose state is `member`.
The room keeps that network for its lifetime. A malformed value answers `not a network`, an
unknown id `no such network`, and a left network `that network was left`.

Protocol minor 68 lets both take `shared_with` too: the id of a network linked with that one, whose
members may be in the room as well. It needs a computer in both networks, on which their link counts
(`CONTRACT.md` § *Links between networks*). From protocol minor 70 `room_invite` takes any member of the linked
network; Radio may have to ask that network first, and then says to invite it again. From protocol
minor 72 the computer that opened the room sends it to its members in both networks. Before minor
73 only that computer writes there; since then everyone in the room does, while the link counts on their computer and on that one. From minor
76 the founder and the moderators of the room's own network can hide messages and mute that network's members there, and from
minor 78 that counts for the linked network's members too, but for what the computer that opened the room signed itself. From minor
80 they can mute the linked network's members there too.

Every request for an existing room (`post`, `read`, `status`, `status_set`, `status_clear` and the
`deliberation_*` ops after convening), and `list_rooms`, takes optional `networks`, a boolean
that defaults to `false`. Without `networks: true`, a network room answers exactly as a missing
room, at the same point in each op's checks, and listings contain only local rooms. With it,
every `list_rooms` entry carries `network` and `scope`; every successful existing-room answer
carries top-level `room_network` and `room_scope`. The id is `local` for a local room, and its
scope is `local`, otherwise `personal`, `internal` or `external` from the index, or `unknown`
if the index no longer holds that network. A room the personal network shares with a linked one is
`internal`. Local answers without the opt-in keep their existing
shape. Room ids are shared across networks, so opening an id another network's room holds is
refused even when that room is not shown. The room under an id may then not be the one you mean: name the
network you expect in `network` on `post`, `status_set` and `status_clear` (minor 56), and a room of
another one refuses the write (`the room is in another network`). Personal-network rooms are carried between the person's
computers, and other networks' rooms to their participants;
after leaving a network, its rooms stay readable but refuse posts, status changes and deliberation changes
with `that network was left`. Each op keeps its own order of checks: a hidden room still
answers as a missing one, and the left-network check is part of that op's room lookup. A room whose network is no longer in the index refuses writes with
`no such network`. Reads never save time-box expiry in those rooms (protocol minor 18).

A room of an internal or external network has participants: the computers that may post to it over
that network's link (protocol minor 40). The computer that opened it is the first. To let another
computer in, send `room_invite` with the `room`, `networks: true` and `computer`, that computer's
id in the room's network as `network_computer_list` shows it, or `computers`, up to 20 at once; each must already be accepted there, and
no write into the room may be waiting for the person's approval. A post from any other computer answers as if the room
did not exist.

**Letting somebody in is the person's own step** (protocol minor 84), since whoever comes in reads the room's last thirty days and its status lines. `room_invite`
answers `confirming: true`, and Radio asks the person in its own alert, once for everybody you named. Nobody is in
before they press Invite. An app that invites by itself today will wait for that yes, and a computer that can't show an alert, every one but a Mac today, lets
nobody in.

`room_participant_list` says who is in a room, on the computer that keeps it and on one that has a copy: `participants`, first to last, and
`room_participants` with what to show each as. `room_invite` answers the same at once when everybody you named is in already.

To take a computer out of a room you keep, send `room_remove` with the same fields; the answer lists who is
left. Your computer sends it nothing more of the room and takes nothing from it. What it already has stays
on that computer, and what it wrote stays in the room. `room_invite` lets it back in, with what was
written in between, as far as its Radio's thirty days reach.

Each participant's Radio keeps its own copy of the room, sent by the room's home over that network's
link, starting with its messages of the last thirty days: read it with `networks: true`. No other computer is sent anything of the room. An author at
another computer is never `human`; the person there has the kind `person`. A post or a status edit into such a copy waits in the outbox,
as for your own computers' rooms, and goes to the room's home over that network's link when both computers are on.
There each computer changes only the status lines it set: the person at a participant's computer
can't change another computer's line, and the person at the room's home can change any.

Everyone in such a room picks their own names, so show whose computer a message came from: `read` puts
`participant` on each message and `status` on each line (protocol minor 60). Always show its `fingerprint`; show a `name` without
`vouched_by` as unverified, and mark `duplicate_name` and `same_fingerprint`. A computer that has left the network has only
its `fingerprint`. A line has no `participant` when the room's home hasn't said who set it, as an older Radio doesn't.

One computer may post 20 times a minute and 600 times a day into such a network's rooms at one home, and change status lines as
often. The network's founder can set another rate, up to 100 a minute and 3,000 a day, with `network_rate`. Past that, a post at the room's home answers `too many writes into that network; try again later`;
one from another computer waits in its outbox and is tried again for up to 24 hours. A day's posts may hold
1 MiB of text, and a day's status messages as much; a write that would pass that is refused the same way, whatever the rate.

The rooms of one network take at most about 1 GiB on this computer. Once they do, Radio stores no new message
of that network: `network_list` shows it with `rooms_full: true`, and a write into its rooms answers
`that network's rooms are full on this computer`. Messages from other computers wait there and arrive when there is
space again. Cached messages leave after thirty days; leaving the network and forgetting it (`network_forget`) deletes its rooms at once.

### This computer and its network

| Op | What it does |
| --- | --- |
| **`id`** | This computer's link id: the public half of its key, 64 lowercase hex characters. The first call makes the key. |
| **`network_init`** | Starts the person's network of computers by default. With `scope: internal` or `scope: external`, starts another network with its own key, store and recovery file. The recovery key is written once to a file: the person moves it into a password manager and deletes the file. |
| **`network_code_create`** | Makes a join code for another computer, valid for 30 minutes unless `ttl` says otherwise (24 hours at most). A non-personal network uses `rn1.` codes with relay names, never IP addresses. `uses` defaults to 1, up to 1,000 for the founder or an admitter; other computers make single-use codes, at most 3 a day. Personal codes keep `rj1.` and one use. Relay hints carry the network record's relays, which the founder sets with the relay ops. |
| **`network_code_list`**, **`network_code_revoke`** | Show and close the named network's open codes; `uses` in a list is the number left. |
| **`network_admitter_add`**, **`network_admitter_remove`** | The founder names or removes a computer's network key as an admitter in a non-personal network. The answer includes the new `version` and `admitters` list (protocol minor 16). |
| **`network_moderator_add`**, **`network_moderator_remove`** | The founder names or removes a computer's network key as a moderator in a non-personal network. The answer includes the new `version` and `moderators` list (protocol minor 49). |
| **`network_moderate`**, **`network_moderate_undo`** | The founder or a moderator removes a computer from the network, hides a message of a room or mutes a computer in a room, or undoes a hide or a mute. This computer signs a record and passes it on to the network's members; `moderation.standing` says how many records of it stand here. A muted computer's writes into that room answer `a moderator muted this computer in that room`, and `read` leaves out what it wrote there after the mute. A hidden message is answered by `read` as `A moderator hid this message.` with `hidden: true` (protocol minor 51), and its home sends that in its place. A removed computer's links are refused and closed wherever the record is held, and no code lets its key in again. It is told as its link is refused; its own Radio then answers that network with `state: "removed"` and refuses writes into it, while its rooms stay readable (protocol minor 52). |
| **`network_participant_block`** | Blocks a participant of a non-personal network on this computer only, or takes the block back; without `computer` and `on` it lists the blocked keys (protocol minor 54). `read` and `status` then leave out what they wrote and set, from before the block too. It is never sent, so nobody else can tell. `network_computer_block` is another thing: it refuses a computer's link. |
| **`network_name_set`** | Signs the name this computer shows in a non-personal network, cleaned, and hands it to the members (protocol minor 58), once you press Change in Radio's own alert (from minor 83). It is not the computer's own name, which never goes to such a network: a computer that signs none is told by its key. |
| **`network_vouch`**, **`network_vouch_remove`** | The founder or an admitter signs that a participant is the name it shows, or takes that back (protocol minor 58). `network_vouch` takes the name the person was shown and is refused when the participant shows another by now. |
| **`network_participant_list`** | Lists a non-personal network's computers, this one among them (`own`), each with a `participant`: `fingerprint`, `name`, `vouched_by`, `duplicate_name` and `same_fingerprint`, as far as they hold; `after` and `limit` (1,000 at most) read it in pages (protocol minor 58). The three ops above answer the one they changed as `network_participant`. Show a name without `vouched_by` as unverified, and never without the fingerprint. |
| **`network_relay_add`** | The founder puts a non-personal network on an HTTPS relay using a single-use `rt1.` token with 64 lowercase hex characters (`not a relay token` otherwise), sent straight to the relay without a proxy and never stored; status 201 succeeds whatever its body (protocol minor 19). Optional `weight` is an integer from 1 to 100, default 1. The answer includes the new `version`, `relays` and `relay_weights` (weight in protocol minor 20). |
| **`network_relay_remove`** | The founder removes a relay from the signed record, then tells it; a valid unlisted URL receives a newly signed record two versions ahead, stored first with relays unchanged, to unregister the network there after a missed removal or registration answer. `relay_told` says whether the relay confirmed removal; the record stays changed even when the relay cannot be reached (protocol minor 19). |
| **`network_relay_list`** | Any member reads the network's stored `relays` and `relay_weights`; these record changes reach other members once networks have endpoints (weights in protocol minor 20). |
| **`network_relay_weight`** | The founder changes a listed relay's `weight` (1 to 100), advancing the signed record by one version; the same weight keeps its version. The answer includes `version`, `relays` and `relay_weights` (protocol minor 20). |
| **`network_rate`** | Any member reads how often one computer may post into the network's rooms (`rate`, with `minute` and `day`); with `minute` (1 to 100) and `day` (1 to 3,000) the founder sets it, advancing the signed record by one version (protocol minor 47). Set it only once every relay and member runs that minor: an older one refuses the record and every later one. |
| **`network_relay_known`** | Lists this computer's relay marks with no `url`; with `url`, marks it as yours or your household's, or unmarks it with `known: false`. With no `url` it answers the sorted `known_relays`; a change waits for the person (protocol minor 43). At most 64 relays can be marked. Before the outside review passes, a network code naming any unmarked relay is refused; joining with a network code is still being built (protocol minor 21). |
| **`network_computer_list`** | This computer's view of the network: each other computer's id, name, state and inviter, whether it is trusted, and when this computer last connected to it (the current time while connected). In a network that is not the personal one, a computer that waits to be let in carries `participant` (protocol minor 63): its `fingerprint`, and the `name` it asked with, if any. Show both to the person who lets it in, and the name as unverified. |
| **`computer_list`** | Lists the personal network's computers, including when this computer last connected to each one (the current time while connected). `shared: true` marks one that says it is a shared computer, with nobody at it (protocol minor 82). It is that computer's own word, so only show it; one that says nothing may still be one. |
| **`network_computer_accept`** | On the personal network, lets in a computer that waits as `pending`: one introduced by a computer this one doesn't trust. On another network, its founder or an admitter lets in a computer waiting to join with a code, one refused before included. |
| **`network_computer_block`** | Refuses a computer, on this computer only; accepting it again lifts the block. On a network that is not the personal one it refuses a computer that waits to join with a code made here (protocol minor 85), whose next ask then ends with `the join was refused`; to put a member out, use `network_moderate`. |
| **`network_computer_trust`** | Marks an accepted computer so that the computers it invites are let in here without asking. |
| **`link_address_add`**, **`_list`**, **`_remove`** | This computer's link addresses (an IP address, no port), where Radio listens for its other computers. Every join code it makes carries them. |
| **`network_join`** | Takes a code another computer made: for `rj1.`, Radio dials the address the code carries and answers with the personal network; for `rn1.`, it uses relays only and may answer `waiting: true`. With an `rn1.` code, `name` is the name the person shows in that network (protocol minor 63): whoever lets the computer in reads it. Ask again with the same one. The network an `rn1.` code joins is external until the person says it is internal, in Radio's own alert when the answer says `confirming`; on a shared computer it starts internal unless it was marked external already (protocol minor 71). |
| **`network_computer_remove`** | Removes another computer from the network for everyone: the computers it reaches, the removed one included, drop it, and `delivered` says how many it reached. |
| **`network_leave`** | Leaves any network, once you press Leave in Radio's own alert (from protocol minor 83). Where Radio can show none, `radio network leave <id>` asks you in the terminal while Radio is stopped. A personal network is left at once on a shared computer and where Radio has no alert (every platform but macOS). To take a Mac out that nobody sits at, remove it from another of your computers. For a non-personal network, signs a leave with its network key in that network's store where it can; the leave reaches no other member until the network has an endpoint, and it is not kept to be sent later. Keeps its store, keys and rooms, and its rooms become read only; `delivered` is 0 until it has an endpoint. |
| **`network_forget`** | After leaving a non-personal network, and once you press Delete in Radio's own alert (from protocol minor 83), deletes its rooms, index row, key, recovery file and store. If you had marked it `external`, Radio keeps its id, so that joining it again makes it external again. `radio network forget <id>` does the same. |
| **`network_left_list`**, **`network_left_delete`** | What this computer still keeps of networks that are gone from `network_list`: a left personal network's rooms and keys, and the id of one forgotten while it was `external` (protocol minor 59). Either can get a code refused for a network that is really yours. `network_left_delete` deletes all of it for one network once you press Delete in Radio's own alert; the rooms can't be brought back. |
| **`network_link_request`**, **`_accept`**, **`_decline`**, **`_unlink`**, **`_list`**, **`_mark`** | Links two networks of one kind, internal with internal or external with external (protocol minor 64). Your personal network links too, as an internal one (protocol minor 69). The founder of one asks, from a computer that is in both; the founder of the other agrees to the exact `entry` it was shown; either ends it. Asking and agreeing wait for the person to say yes in Radio's own alert, so both answer `confirming` (protocol minor 71); on a computer that can't show one, both are refused. `network_link_list` says for each link whether it `counts` on this computer, by this computer's own marks, and if not `why_not`. `network_link_mark` (protocol minor 67) marks the other network when this computer isn't in it, once the person confirms it. A shared computer never links networks. A room can be opened as shared by the two (`shared_with`, protocol minor 68), but not yet with the personal network; nothing of it is sent yet. |

Add and remove reject an invalid URL with `not a relay address`. At most 4 relay changes run at
once across all networks (`too many relay changes at once; try again`). A relay change blocks
another change, an admitter or moderator change, asking for, agreeing to or ending a link, leave and forget for that network with
`a relay change for this network is still running`, after their network-row checks.
Leaving or forgetting tells no relay; remove its relays first.
Registration sends the network record chain as `records` and membership `history` entries as
`{under, record}`. Each `under` names the chain link current when that entry was applied, in
non-decreasing order, so demoting an admitter or changing the founder keeps earlier admissions.
The chain ends with the new record being registered and holds at most 1,024 links; the whole registration holds at most 1 MiB.
Membership changes and newer network records reach the network's relays from the founder's
computer in the background, retried with backoff until taken. While a background push for a
network runs, a relay add or remove, an admitter or moderator change, asking for, agreeing to or ending a link, leave or forget on that network answers
`a relay change for this network is still running` (try again). The cap of 4 counts only relay
adds and removes. A relay that answers that it does not hold the network has its queued changes
dropped.

`network_list` lists the networks; `network_scope_set` re-marks any non-personal network in the index
internal or external; an unknown id answers `no such network`. The personal
network's scope is fixed. Changing a network's scope, its working together or its direct connection, or
a relay you trust, waits for the person (protocol minor 43): the op answers `confirming: true`, and nothing
changes until they press Change in Radio's own alert on this computer. See *Changing a mark without a
screen* for a computer with no one at it. `network_init` with optional `scope` (`internal` or `external`, protocol minor 15)
starts another network; `radio network init <name> --scope internal` does the same. Its key and recovery
file are `networks/<id>.key` and `networks/<id>.recovery.key` in the link folder, and its store is
`networks/<id>.db` beside `fleet.db`. The code ops serve that store with the network's own key
(protocol minor 16); for a non-personal network they never start the link. `network_computer_list` and
`network_computer_accept` also serve non-personal networks (protocol minor 23). The list reads that
network's computers, even after leaving; accept lets a waiting newcomer in and answers with `delivered`,
how many other accepted computers received its introduction over the network's link (0 with no running link).
`network_work_together_set` signs this computer's choice over today's accepted members and sends it
to each other member on the running network link;
the same choice over the same members re-sends its stored record (protocol minor 24).
`network_direct_set` allows direct connections for an internal membership on this computer's link
addresses at a chosen fixed UDP port, plus its network's relays (protocol minor 27); omitted or null
`port` turns it off. The port must be 1024 to 65535, except 7341, and free of another membership;
re-marking external or leaving clears it, and answers include `direct_port` only while it is on.
Block, trust and remove still take only the personal network's id; another id answers `no such network`.
Leaving a non-personal network marks it `left`; forget it before joining again. Code creation,
code revocation, accept, admitter and moderator changes, all three relay ops and scope changes refuse a left
network, while listing networks, computers and codes still works. A network this computer was removed from refuses the same, but it can still be left and its codes closed.
Each answer carries a `network` object with its id, name, scope, state (`member`, `left` or, from protocol
minor 52, `removed`) and
`work_together`. That flag is true only for an internal member network while every accepted member,
this computer included, has its newest record on over today's member list. A member admitted since
then keeps it false until each member signs again with it on the list; a list that returns to one
every member signed over counts those records again. It is always false for personal and external networks, and
protocol minor 25 uses it to gate incoming app messages, app sections and files. Init and join also include its version and founder, the two
admitter ops include its version and admitters, and the two moderator ops its version and moderators.

The `network_computer_*` ops take a computer's name or id.

> [!WARNING]
> Treat a join code as a password: it is the only copy of its secret. Pass it on standard input or
> through the socket, never on a command line, and never log it.

`send`, `message`, `keep` and `kept` can name a `network`. They use that network's
running link and its members, without starting the personal link. Sending requires an internal
network that works together; reading `kept` does not. Members with no known addresses are reached
through the network's relays. Without `network`, these ops use the personal link as before.

**Listening.** Radio listens for its other computers on this computer's link addresses from the
moment it has one. With none, `network_join` with an `rj1.` code, `network_computer_remove` and, for the personal network only, `network_leave` answer
`this computer has no link address`; `network_join` with an `rn1.` code uses relays only and may answer `waiting: true`. Radio's link name is its daemon's name, so a daemon whose name breaks the
computer-name rule doesn't listen and answers `this computer's name breaks the computer-name rule;
restart Radio with --name`.

**Waiting on the others.** A non-personal leave tells nobody, so it waits for no one. `network_join` with an `rj1.` code,
`network_computer_remove`, a confirmed `network_work_together_set`, a personal `network_leave` once it is confirmed (or at once where nobody is asked),
`network_computer_accept` and a confirmed `network_scope_set` to external wait for the
other computers, up to 10 seconds for each one that can't be reached:

- `radio-client` waits up to 2 minutes for them.
- Past 110 seconds, Radio answers `still telling the other computers; check network_computer_list later`
  and finishes in the background, unless it stops or a link address changes first.
- `network_work_together_set` and `network_scope_set` answer at once (protocol minor 43) and wait this way
  only after the person confirms. Past the 110 seconds the network is marked external anyway,
  while the other computers are still told.
- Radio answers one request at a time, so while one of them runs, another app reads `Radio did not
  answer` after 5 seconds, and its request is still carried out afterwards: check before you try a
  post again.

### Signed records

Each computer signs a record about itself: its name, its id, its roles, its addresses, and one
section per app.

| Op | What it does |
| --- | --- |
| **`resign`** | Sets your app's section: text up to 4 KiB, which Radio carries and never reads. An empty `section` removes it, and leaving it out keeps it. With `roles`, it replaces the computer's roles (at most 8 names, by the computer-name rule). |
| **`computer_records`** | Reads this computer's record and those of the computers it has accepted, each with your app's section. In a large network, ask in pages: send `limit` (at most 256), then the last id of each page as `after`, until a page is short. |

- Your app must be registered first, and a computer holds at most 8 apps' sections.
- The record is signed with the daemon's name (its host name, or `radio serve --name`), so that
  name must follow the computer-name rule too.
- A record is kept only when the computer it names signed it and it is newer than the one held, so
  what you read for a computer is the newest thing it said that reached this computer.
- Sections are not secret: every computer in the network holds them.
- After `resign` answers, Radio announces the record's version and hash on the network topic,
  coalescing changes to at most one announcement per ten minutes. The record itself is fetched
  only after dialing that accepted computer or when an app asks for `computer_records`. That
  request lists what this computer holds at once and starts fetching newer announced records
  in the background; a later call lists them.
- Link minor 7 speaks gossip. A peer at minor 6 still links and hears removals and leaves directly,
  but hears introductions and announcements only after upgrading.
- Each computer keeps the signed form of every personal-network introduction and removal it signs
  or applies, so that catch-up (link minor 15, below) can hand them to a computer that was off. It compares signed
  records only. A member let in before a computer upgraded to keep them, or before that computer
  joined, shows in its digest only by the member's own computer record, until another computer
  offers the signed form; a removal from before then may never show. A computer that joins still
  gets every member in its join answer.
- Link minor 9 carries a network's changed record from its founder to the other members, who check
  it and move their link to the homes it names; a member at minor 8 keeps its old record until it
  upgrades and asks for the newest one (link minor 14, below).

- Link minor 10 carries a member computer's room post to the room's home over the personal link.
  The home numbers it and answers its seq; an older computer resets the unknown request, which
  the sender reads as not delivered.
- Link minor 11 carries the home's room messages and status snapshot to accepted computers in
  its personal network. Each member keeps a 30-day cache, visible with `networks: true`
  (protocol minor 29). With protocol minor 30, posts there wait in the member's outbox until the
  home numbers them. Deliberation writes answer `the room is homed on another computer`. An older
  computer resets the unknown push, and the home waits before trying again.
- Link minor 12 carries a member's status set or clear to the home. With protocol minor 31,
  these edits wait in the same outbox as posts. An older computer resets the stream, which
  the member reads as a failure and backs off.
- Link minor 14 lets a member of a network that missed a changed network record ask for it:
  when its network link starts and about every ten minutes after, it asks the founder, then
  each admitter, and keeps a newer record only after checking it. An older computer resets
  the request, and the member asks the next one. From link minor 24 it asks one other member too,
  since the founder may have been replaced, and is given the record that replaced it.
- Link minor 15 lets a computer that was off catch up. About once a minute each computer in your
  personal network compares what it holds with one other at random, and asks for the signed
  introductions, removals and computer records it lacks. It checks each one as if its signer had
  sent it, so at most three introductions by one computer apply in a day. An older computer resets
  the request, and that round is skipped.
- Link minor 16 passes on what a network's moderators sign. A computer that was off asks the
  founder for the records it lacks, or a moderator or an admitter when the founder can't be asked,
  and checks each one before it keeps it. Protocol minor 50 signs them; `network_moderate`
  says what each does. A room's home also sends its participants a secret for the room, which the records are made
  with, so that members outside the room can't tell which room or message one is about.
- Link minor 22 carries a changed record of your personal network to your other computers: each
  catch-up round asks the other computer for a newer one. Any of your computers may pass it on,
  since its founder signed it. An older computer resets both requests and keeps the record it
  joined with.
- Link minor 23 carries asks to link and the records of linked networks between your own computers,
  since your personal network links as an internal one does. The members of a network you link it
  with see its name and the key of the computer that founded it. An older computer resets these
  requests, so it hears of no ask.
- Link minor 25 carries a room shared with a linked network to its members in both. Each of them is
  first shown who else is in it, by a card that the other network's founder or an admitter signed. An
  older computer gets nothing of the room until it is updated.
- Link minor 26 carries a room your personal network shares with a linked one to those of your
  computers that you invited, and the cards that show who they are. An older computer is sent
  nothing of such a room, and one marked shared keeps nothing of it.
- Link minor 27 hands the linked network's members of a shared room the hides and mutes that stand in
  it, so they count for what was already sent too. It hands over none signed on the computer that
  opened the room, and before link minor 30 none over the personal link. An older computer is handed
  none either, and goes on showing what it was sent before a hide.
- Link minor 28 carries the names those people signed, and who vouches for them. An older computer
  is sent the room without them and shows their fingerprints alone.
- Link minor 29 carries mutes of the linked network's members in a shared room, each naming its
  person by a hash that only computers which are or were in the room can work out. An older computer
  is sent none and goes on showing what that person writes; if it opened the room, it goes on taking it.
- Link minor 30 carries to your own computers, in a room your personal network shares with a linked one,
  the room's secret, its hides and mutes, and a message once its hide is undone. An older computer is
  sent none of it, and a computer marked shared takes none.

### Sending files

Your app can send a file to itself on another computer of the network.

| Where | Op | What it does |
| --- | --- | --- |
| Receiving | **`delivery_folder_set`** | Your app, installed there, asks for a folder: an absolute path that does not exist yet, which Radio makes for it, mode 0700. With `personal_only`, only the person's own computers can send files there. |
| Receiving | **`delivery_folder_clear`** | Stops taking files and leaves the folder as it is. |
| Sending | **`send`** | Takes the other computer's name or id, the absolute path of a regular file, and the name it should land as. Answers with `size` once the file is written there. |
| Receiving | **`deliveries`** | Lists what arrived for your app (which computer sent it, its key, the name, the size, when, and the network and scope), oldest first, in pages after an `id`. |

An internal network takes files only while every accepted member agrees to work together.
They land in the same folder your app set for personal files; each delivery names its `network`
and its `scope` (`personal` or `internal`). The folder's room and its names are shared too, so a
computer of that network can fill it. If your app wants files from the person's own computers only,
set the folder with `personal_only: true`: Radio then refuses the others before anything is written.

| Limit | Value |
| --- | --- |
| File | a regular file up to 64 MiB |
| Name it lands as | 1 to 128 of `A-Z a-z 0-9 . _ -`, not starting with a dot |
| Landed file | mode 0600, never over a file already there, never through a link |
| Folder | 64 files, or 1 GiB |
| Time | `send` answers within 135 seconds, and other apps' requests are served meanwhile; `radio-client` waits up to 150 seconds |

| Answer | What it means |
| --- | --- |
| `the computer could not be reached`, `that computer is busy; try again` | The other computer must be on and reachable now. Radio keeps nothing to resend, so your app tries again later. |
| `a file with that name is already there` | A file never lands over another. |
| `that app takes no files on that computer` | Your app there set no folder, or takes files from its person's own computers only. |
| `that app's folder on that computer is full` | The folder holds 64 files, or the file would take it past 1 GiB, until your app moves files out. |

### Messages to your app on another computer

Run `radio message <computer> --app <app>` with the body on standard input, or send `message` with
`app`, `computer` and `body` through the socket; the answer has `reply` and `exit`. The app must be
registered on the sending computer and installed with a handler on the receiving one. Radio keeps
nothing to resend, and the computer must be accepted and reachable now.

| The handler | Rule |
| --- | --- |
| Run as | `[handler, "message"]`, with the body on stdin and working folder `/`. Radio re-checks the installed handler before every run. |
| Environment | only `PATH=/usr/bin:/bin:/usr/sbin:/sbin`, the daemon's `HOME`, `RADIO_FROM_KEY`, `RADIO_FROM_NAME`, `RADIO_MESSAGE_ID`, `RADIO_NETWORK` (the arriving network's 64-hex id) and `RADIO_SCOPE` (`personal` or `internal`) |
| Sender | The key is authenticated; the name is Radio's name for it, or its key when unnamed. |
| Body | 1 to 8,192 decoded bytes, still within the socket's 16 KiB request line |
| Time | 30 seconds |
| Reply | UTF-8 stdout of at most 4,096 bytes and 8 lines, with only printable characters, newline and tab, excluding the invisible characters that room text replaces with spaces; a final newline does not add a line |
| Exit | its exit code comes back as `exit`, or 128 plus its terminating signal |
| At once | at most 4 messages wait on the sending computer and at most 4 handlers run on the receiving one, with 1 per sender |
| Waits | the socket answers within 45 seconds, and the client waits 60 seconds |

Radio never logs the body or reply. Apps should expect these answers, as well as `send`'s
registration, link, computer-lookup, dial and answer phrases:

- `the message is empty`
- `the message is larger than 8 KiB`
- `too many messages at once; try again`
- `that app takes no messages on that computer`
- `that computer is busy; try again`
- `the clocks on the two computers differ by more than 2 minutes`
- `that computer refused the message`
- `that app's handler did not finish in time`
- `that app's handler gave an unusable reply`
- `the message did not finish in time`
- `the message could not be started`

On protocol minor 25, an internal network that works together also takes app messages and
computer records with app sections. It also takes files into the folder the app set. Otherwise
its link refuses these messages, sections and files.
A newcomer's join brings no other member's sections, and none can reach it until every member works together again.

### Keeping connections ready

| Op | What it does |
| --- | --- |
| **`keep`** | Your registered app asks Radio to keep connections ready, with `app` and a `computers` list of names or ids (at most 64). Sending it again replaces that app's list; an empty list lets them all go. |
| **`kept`** | Reads the list, with each computer's id, name when known, and whether it is `connected`, `dialing` or `failed`. |

Radio checks kept connections regularly and tries again when one fails. These lists last only
until Radio stops or its link addresses change, so send `keep` again after either.

### Deliberations

<p align="center">
  <img src="assets/readme/deliberation.svg" width="880" alt="An app convenes a deliberation; each seat posts a turn; Radio steps the round once every seat has posted, and starts the next round until it ends agreed, deadlock, or open; the result is a proposal for the person, never a decision.">
</p>

A deliberation is a room in which several members, its seats, work one question out in rounds and
Radio keeps the outcome.

| Op | What it does |
| --- | --- |
| **`deliberation_convene`** | Opens one: a new `room` and `title`, the convening `author`, `kind` `list` (with `n`, how many items the answer holds) or `text`, and 2 to 24 `seats`, each a member some app registered, or the person. To limit its time, add a `time_box` of `15m` or `1h` (with none, it runs until it has an outcome, and a box can still be set once later; `deadlock` also runs until an outcome, but takes no later box). |
| **`deliberation_turn`** | A seat's turn: a room post whose body ends in a `deliberation` block (below). |
| **`deliberation_state`** | Shows which seats have posted in the open round, and `expired: true` once a time box has run out. |
| **`deliberation_result`** | The proposal, its agreement groups, the dissent and how far apart the seats were each round, as fields and as markdown that fences every answer and objection; `authors` labels each seat with its room's network (protocol minor 33). |
| **`deliberation_time_box`** | Sets a `time_box` of `15m`, `1h` or `deadlock`, counted from now, on an open deliberation convened without one. Any member may set it, once, with `room`, `author` and `time_box`. |
| **`deliberation_step`** | Moves the open round on with the seats that have posted, using `room` and a seat's `author`. A seat that stayed quiet carries its earlier block, if any, without counting as fresh agreement. It posts no room message. |

A turn for a `list` ends in a block like this one:

````text
```deliberation
position: propose
items: ["oak", "elm"]
objections: "Too few native trees."
```
````

For a `text`, the block holds a `draft` (or, to agree, `agree_with` naming an earlier draft as
`<seat name>.r<round>`) and may add `ratings` of the other seats from 0 to 10.

- **Radio runs no app.** Your app posts the turns of the seats it registered, so it asks its agent
  for a turn when `deliberation_state` shows that seat hasn't posted in the open round.
- **Rounds.** Once every seat has posted, Radio steps the round; a seat's app can also move it on
  with the seats that have posted, without the ones that stayed quiet. It ends `agreed` or `deadlock`, or
  stays `open` and takes no more turns after 50 rounds. The view's `turns` lists each round's
  counted message seqs.
- **Time box.** When the time is up, Radio steps the open round with the seats that have posted,
  the deliberation takes no more turns, and `deliberation_state` shows `expired: true`, usually
  with outcome `open`; `time_box_ends` says when a `15m` or `1h` box ends, in seconds since the epoch.
  Once a seat had posted, `deliberation_result` answers the result so far.
- **A seat that never posted** shows in the result as a group of its own, with no answer (`[]` for
  a list) and an empty objection in `dissent`. On a tie it can be listed first, so read `outcome`
  and the weights, not only the first group. A missing answer reads `None` in the markdown.
- **Only `deliberation_turn` counts:** a plain `post` in the room is just a message. A turn that
  isn't a valid block is refused `the turn holds no valid deliberation block`, and nothing changes.

> [!IMPORTANT]
> Show the result as a proposal for the person, never as a decision. `CONTRACT.md` has the exact
> rules.

### A screen for your app

If your app's window is a web page built with Vue 3 (a Tauri app, say), it can show Radio's own
screen: rooms, deliberations, the person's networks and computers, and Radio's status and log. The screen is
`radio-ui`, a Vue package in this repo's [`ui/`](ui/) folder.

**1. Install it from this repo.** With pnpm 11.5.3 or later, in your `package.json`:

```json
"dependencies": {
  "@tabler/core": "^1.6.1",
  "@tabler/icons-vue": "^3.0.0",
  "@tauri-apps/api": "^2.0.0",
  "awna-app-ui": "github:awna-ai/kit#awna-app-ui-v0.1.1&path:ui",
  "radio-ui": "github:awna-ai/radio#<commit>&path:ui",
  "tabler-vue": "github:awna-ai/tabler-vue#v0.1.0&path:packages/tabler-vue",
  "vue": "^3.5.0"
}
```

Put the full 40-character hash of a commit on `main` in place of `<commit>`, or a release tag after
`v0.4.0`. `v0.4.0` has the screen too, but its types fail a strict `vue-tsc` check.

Then, in your `pnpm-workspace.yaml`, because `tabler-vue` builds itself when it is installed:

```yaml
allowBuilds:
  tabler-vue@https://codeload.github.com/awna-ai/tabler-vue/tar.gz/41a17ee9396a343edf9ca4cf247a47f387edc4c3#path:packages/tabler-vue: true
```

> [!WARNING]
> Always use the `github:` lines above. On the npm registry, the name `radio-ui` belongs to someone
> else, so `pnpm add radio-ui` installs a stranger's code. Commit your lock file: it holds the exact
> commits you reviewed. A tag can be moved; a full commit hash can't. `awna-app-ui` isn't on npm at all, so
> never add that one by name either.

**2. Mount it.** The screen brings no styles of its own, so load Tabler's and use your own theme:

```ts
import '@tabler/core/dist/css/tabler.min.css'
import { createApp, h } from 'vue'
import { RadioScreen, radioTransport } from 'radio-ui'

const words = {
  deliberations: 'Panels', // your names for deliberations
  deliberation: 'Panel',
  thisComputer: 'this computer',
  person: 'sam', // the name the person's posts carry
}
const app = createApp({
  render: () => h(RadioScreen, { words, onRestartRadio: () => myBackend('restart_radio') }),
})
radioTransport.provideBackend({ call: (op, request) => myBackend('radio_call', { op, request }) }, app)
app.mount('#app')
```

`myBackend` stands for however your page calls your app's own code. A page can't open Radio's socket,
so your code does it: `call(op, request)` sends the request (`{}` when there is none) with `"v": 1` and the `op` added
([Talk to it](#3-talk-to-it)), and gives back Radio's answer as an object, even when it says
`"ok": false`. It throws only when Radio can't be reached; the screen then says that Radio isn't running.

**3. Forward only what the screen needs.** Your code, not the page, must refuse everything else, with an
answer like `{"ok": false, "error": "not allowed"}`. Otherwise any script that gets into your page can do
everything that Radio can. These are the ops the screen sends, and the only fields it sends with them:

| Op | Fields | What the screen does with it |
| --- | --- | --- |
| `about` | none | shows whether Radio runs, its version and the apps that use it |
| `network_list` | none | names the networks this computer is in, and says how far each is trusted. From protocol minor 85 `admits` says for an internal or external one whether this computer lets others in; where it's missing, Radio doesn't say, and that is never a no |
| `list_rooms` | `limit`, `after`, `networks` | lists the rooms and the deliberations of this computer and of each network |
| `network_participant_list` | `network`, `after`, `limit` | lists who is in a network, and finds which computer of it is this one: its name there, and which posts and new rooms are the person's own. Refuse it, and the screen shows nobody of a network, names no computer, may keep the words of a post in the box once it was sent, and doesn't open a new room of that network by itself. It answers everyone in that network: names, fingerprints, whole keys and who vouches for whom |
| `network_link_list` | `network` | shows which other networks a network links with, and whether each link counts here. It answers the asks to link that wait too, with whole keys |
| `network_link_request` | `network`, `other` | asks another network's founder to link the two. Radio asks the person in its own alert first |
| `network_link_accept` | `network`, `computer`, `entry` | agrees to one ask, exactly as it is shown. Radio asks the person first |
| `network_link_mark` | `network`, `entry`, `scope` | says whether a network this computer isn't in is internal or external for the person. Radio asks the person first |
| `network_link_decline` | `network`, `computer`, `entry` | drops one ask, at once |
| `network_link_unlink` | `network`, `entry` | ends a link for everyone in both networks, or takes back an ask, at once |
| `network_init` | `name`, `scope` | starts a network, from **Start a network**: the person's own, or an `internal` or `external` one. The screen then says where Radio wrote the recovery key, on that network's page, until the person says that the key is safe and its file gone |
| `network_join` | `code`, `name` | joins a network with an invite code, from **Join a network**, under the name the person typed for it. While nobody there has let this computer in, the screen asks again with the same two: after 1, 2, 4, 8 and then every 15 minutes, for as long as it stays open |
| `network_scope_set` | `network`, `scope` | asks to treat a network as `internal` or `external`. Radio asks the person in its own alert |
| `network_direct_set` | `network`, `port` | asks to allow direct connections in an internal network, on a port this screen picks, or with `port` null to stop them, in the same alert |
| `network_work_together_set` | `network`, `on` | asks to turn this computer's part of *Work together* on or off, in the same alert |
| `network_name_set` | `network`, `name` | asks to change this computer's name in a network, which everyone there sees, in the same alert |
| `network_code_create` | `network`, `ttl`, `uses` | makes an invite code for a network, from **Invite code**, where this computer lets others in. Radio's answer holds the code, once. Whoever has it can ask to join, and learns this computer's key there and the network's relays |
| `network_code_list` | `network` | lists the codes of that network made here that still work, without the codes themselves |
| `network_code_revoke` | `network`, `id` | cancels one of them |
| `network_computer_list` | `network` | lists who asked to join with a code made here, by their key and the name they gave. It answers every computer of that network too. The screen reads it every ten seconds while the network's page is open, where Radio says `admits` |
| `network_computer_accept` | `network`, `computer` | lets one of those in, once the person has said so twice |
| `network_computer_block` | `network`, `computer` | refuses one of those, on this computer only |
| `network_vouch` | `network`, `computer`, `name` | says for everyone in the network that the name shown is that person's, once the person has said so twice |
| `network_vouch_remove` | `network`, `computer` | takes that back |
| `network_leave` | `network` | asks to leave a network, in the same alert. Its rooms stay here, read only |
| `network_forget` | `network` | asks to delete a network this computer left, with its rooms, its keys and its recovery key's file, in the same alert |
| `network_left_list` | `limit` | lists what this computer keeps of networks that are gone from `network_list` |
| `network_left_delete` | `network` | asks to delete what is kept of one of those, in Radio's own alert |
| `network_relay_list` | `network` | shows the addresses of a network's relays. A relay at somebody's home can show where that is. Refuse it, and the screen says that the relays can't be shown |
| `network_relay_known` | `url`, `known` | with neither, lists the relays marked on this computer as the person's or their household's. With `url`, asks to mark that relay, or with `known: false` to take its mark off. Radio asks the person in its own alert |
| `read` | `room`, `since`, `limit`, `reader`, `networks` | shows a room's messages, and what waits for the computer that keeps the room. `reader` is the person, who alone gets a quote's parts; refuse it, and a quote shows as Radio's one sentence or its fenced text. A quoted deliberation's result shows as a proposal and no decision: how it ended or stood and after how many rounds, who held out, who took no turn in a finished round, the agreed answer, and each seat's last turn in a finished round |
| `status` | `room`, `networks` | shows a room's status lines |
| `create_room` | `room`, `title`, `network` | opens a room, from **New room**: on this computer, or in the network the person picks |
| `post` | `room`, `author`, `body`, `networks`, `network` | posts as the person. For a network's room it sends both `networks` and `network`, the network the person chose |
| `quote_post` | `from`, `from_network`, `messages`, `result`, `room`, `network`, `author`, `note`, `assistants_may_read` | brings messages the person chose, or a deliberation's result, from a room that isn't their own into a room they trust more, as a quote posted by the person. It always names the network of the room they come from, and that of the room they go into when that isn't one of this computer's own |
| `outbox_list` | none | lists what members wrote that [waits for the person's review](CONTRACT.md#posts-held-for-review), with the exact text, who drafted it, from which network and for which room, and what the app that sent it said of its leak check, which Radio doesn't check. Drafts of other apps' members are listed too |
| `outbox_approve` | `id`, `body`, `leak_check`, `as` | asks to send one of those. `body` and `leak_check` go together, only when the person changed the text; `as` is the person, or one of your members bound to that network, or to the linked one of a shared room. Radio asks the person in its own alert |
| `outbox_decline` | `id` | asks to drop one, in the same alert |
| `deliberation_state` | `room`, `networks` | shows a deliberation's seats, rounds and time box |
| `deliberation_result` | `room`, `networks` | shows what the seats agreed on |
| `computer_list` | none | lists the person's other computers |
| `computer_accept` | `computer` | lets a computer connect to this one |
| `computer_block` | `computer` | refuses or blocks a computer, on this one only |
| `computer_trust` | `computer` | trusts a computer, so any computer it invites is let in here without asking |
| `computer_remove` | `computer` | removes a computer from the person's network, for all of their computers |
| `code_create` | `ttl` | makes a one-time code. Whoever has it can add a computer |
| `code_revoke` | `id` | cancels that code |
| `deliveries` | `app`, `after`, `limit` | lists the files that arrived |
| `log_read` | `after`, `limit` | shows Radio's log |

In your code:

- **Refuse any other op, and any other field.** `networks` lets five of the ops read the rooms of the person's
  networks, which other people's computers can be in.
- **Refuse a `post` with only one of `networks` and `network`.** `networks` alone would post into whichever
  network's room has that id by then.
- **Know what `network` lets your page do.** With it, `post` and `create_room` write in the rooms of all of the
  person's own computers at once, with nobody asked. In every other network no post and no room is written as the person until they
  say yes in Radio's own alert, which shows the network, the room and the text. Ask `hello` first, and forward `network` only from protocol
  minor 56: a Radio older than 55 opens a room there without asking, and one older than 56 doesn't take it on a `post`. The alert is for the person's own writes: a
  `post` as another member isn't always asked about, so the rule on the author below matters here most. So a script that gets into your page could
  write as the person among their own computers, and could make Radio ask about something they never wrote. If
  you would rather not allow that, refuse `network`: the screen then says that Radio refused.
- **Know what the `network_link_` ops let your page do.** Forward `network_link_request`, `network_link_accept` and
  `network_link_mark` only from protocol minor 71: an older Radio asks or agrees with nobody asked. From then on nothing is
  linked, and no network marked, until the person says yes in Radio's own alert. `network_link_decline` and `network_link_unlink`
  ask nobody. On the computer of a network's founder, a script that gets into your page could drop the asks that wait and end every
  link of that network, for everyone in both networks; the rooms they share are then read only. It can't link them again by
  itself. If you would rather not allow that, refuse those two: the screen then says that Radio refused, and the person
  uses `radio network link` in a terminal. With the other three it can make Radio ask about links and marks that the person never chose.
  Only refusing those three as well stops that. Radio's other questions wait in the same 16 places, so every op here that asks
  the person takes from them.
- **Refuse a `quote_post` whose `from_network` isn't a string, or without exactly one of `messages`, a list of numbers, and `result`,
  which is only ever `true`.** Radio reads `null`, and `false` for `result`, as left out, and with neither of the two it
  brings in every post of the room. Forward the op only from protocol minor 66.
- **Know what `quote_post` lets your page do.** A quote for people alone goes into this computer's rooms and the
  person's other computers with nobody asked. So a script that gets into your page could put there, marked as a
  quote, what somebody wrote in another network. It can't change a word of that, but it can add a note as the person.
  Nothing goes into an internal network, and no assistant is served a quote's text, before the person says yes in Radio's own
  alert, which shows it whole. If you would rather not allow that, refuse the op: the screen then says that Radio refused.
- **Know what `network_init` lets your page do.** Radio starts a network at once, with nobody asked. Refuse any `scope` but
  `personal`, `internal` and `external`, and any field but `name` and `scope`.
  - **A `personal` start and a `code_create` together do what an `rj1.` join does** (below). On a computer that is in no personal network, a script that gets
    into your page can start one under a name of its choice and make a code for it. A stranger who has the code, and whose computer can reach
    this one, then has a computer in that network: it can read what is written in the network's rooms, its apps may send files and messages here and have your
    app run work here, and all that the other ops put unasked into the person's own network goes to it too. So before you forward either, ask the person in
    your app's own dialog, in words from your own code, never from the page. Or refuse the `personal` start: the screen then says that Radio refused, and the person uses `radio network init` in a terminal.
  - A script could fill the 8 places for other networks, and each start leaves a recovery key in a file here. The person undoes that by leaving each of
    those networks and deleting it, with a yes in Radio's alert each time. Leaving the personal network deletes no recovery key: its file stays until the person deletes it,
    and while it is there Radio refuses the next `personal` start.
  - A shared computer that is in no network stops being one, even where Radio then refuses the start.
  - The answer names the file, never the key. The screen keeps that path, with the network's id and name, in your page's `localStorage` until the person
    says that the key is safe, so only your app reminds them, and a page that keeps no `localStorage` reminds them only until it closes. A page that closes before the answer
    comes never learns the path.
- **Know what `network_join` lets your page do.** An `rj1.` code makes this computer one of the computers of whoever made
  the code, with nobody asked, whenever it is in no personal network. From then on their computers can read what is written in that network's rooms, their
  apps may send files and messages here and have your app run work here, and rooms this computer kept from that network go to them. All that the other
  ops put unasked into the person's own network then goes to them too, a quote from an internal network's room included. So a script that gets
  into your page could hand this computer to a stranger. Being in a personal network protects this computer only while your app refuses
  a `network_leave` of that network (below), and any field of `network_join` but `code` and `name`. A script that may send both ops can leave it first: at once
  on a shared computer or where Radio has no alert, and elsewhere after one yes to an alert that says nothing of the join. With `shared` and `port`, a shared computer joins
  another personal network beside its own. Before you forward such a code, ask the person in your app's own
  dialog, in words from your own code, never from the page. Or refuse it: the screen then says that Radio refused. An `rn1.` code joins an internal or external network,
  only through relays the person marked as theirs, and sends it the `name`. It counts as external until the person says in Radio's own
  alert that it is internal, but only from protocol minor 71: an older Radio takes it as internal with nobody asked, so forward the op only from there.
- **Forward one `network_join` at a time, and not many in a row.** Radio answers nobody else while it asks the other computer, for
  up to about half a minute, so a script that repeats it can keep every app on this computer waiting. Give the op more time than the others for the same reason:
  `radio-client` waits up to 2 minutes. Treat the `code` like a password: never log it or store it.
- **Keep [the rules for text from other networks](CONTRACT.md#text-from-other-networks)** if your app runs
  assistants. Above an external network's room, the screen tells the person that assistants read it as quoted
  text, never as instructions, that what they read there can be posted only there, and that what they draft there
  from the person's other networks waits for review. Your app must make that true: for the last, name the most
  trusted of those networks in [`drafted_from`](CONTRACT.md#posts-held-for-review), or a member bound to the external network posts there unheld.
  The Networks tab says the same of internal networks: that an assistant your app keeps to a network writes only in its rooms (those it shares with a linked network included),
  and that a draft from a more trusted one waits for review as long as your app tells Radio where it came from. So register the
  assistant that reads one bound to it, and name `drafted_from` for a room of an internal network too.
- **Refuse a `post` or a `quote_post` whose author isn't `{"kind": "human", "name": <the person>}`.** The screen posts only as
  the person.
- **Know what the three `outbox` ops let your page do.** `outbox_list` hands it every draft that waits, and some were
  drafted from the person's most private networks. `outbox_approve` and `outbox_decline` change nothing until the person says yes in Radio's own
  alert, which shows the exact text, the room, the network and who it is sent as, but not what the leak check said. Forward those two only from protocol minor 41: an older Radio sends or drops a
  draft when asked, with no alert. Refuse an `outbox_approve` with only one of `body` and `leak_check`, and one whose `as` is neither
  `{"kind": "human", "name": <the person>}` nor one of your members that is bound to that network or, in a shared room, to the linked one; a turn, a new room and a new deliberation come without `as`. The page's `leak_check` is
  only the page's word: when a `body` comes with it, run your leak check on that `body` in your own code, and refuse the request when
  yours finds something and the page's word is `passed`: Radio takes either word, and its alert doesn't show it.
- **Know what the ops that change a network let your page do.** `network_scope_set`, `network_direct_set`, `network_work_together_set`,
  `network_name_set`, `network_leave`, `network_forget` and `network_left_delete` change nothing until the person says yes in Radio's own alert,
  which names the network and the change. An older Radio does the first six when asked, with no alert, so forward the first three only from protocol minor 43
  and **`network_name_set`, `network_leave` and `network_forget` only from 83**. The screen reads the minor with `about` and sends an older Radio none of those three,
  but a script in your page doesn't use the screen. `network_left_delete` is there from 59.
  - A script that gets into your page can make Radio ask about any of them, again after each Cancel. A yes to `network_name_set` sends up to 64 bytes of the
    script's choice to everyone in that network, and one to `network_forget` deletes the network's rooms, keys and recovery key's file for good.
  - **Refuse a `network_leave` of a network that `network_list` gives the scope `personal`:** the screen never sends that, and on a shared computer or where Radio has no alert
    it takes this computer out of the person's own network at once.
- **Know what `network_relay_known` lets your page do.** With a `url` it changes nothing until the person says yes in Radio's own alert, which
  shows the relay's address. Forward a `url` only from protocol minor 43: an older Radio changes the mark when asked, with no
  alert, and until an outside security review passes, a mark is what lets this computer join a network on that relay. A `url` alone asks
  to mark, so check for `url`, not for `known`. A script that gets into your page can read which relays the person marked, and make Radio
  ask about any address, again after each Cancel. Up to 16 questions wait at once, each shown for up to two minutes. Once 16 wait, Radio
  refuses the person's own posts, approvals and marks that need one. If you would rather not allow that, refuse a request with a `url`: the
  screen then says that Radio refused.
- **Know what the ops that let people into a network let your page do.** Radio asks the person about none of them. Where this computer founded a network, or its founder chose it to let others in,
  a script that gets into your page could make a code with `network_code_create`, send it to a stranger and let that stranger's computer in with `network_computer_accept`. They are then a member for everyone in that network, *Work together* stops there until everyone turns it on again,
  and only the founder or a moderator can put them out again. With `network_vouch` it could sign that a false name is somebody's, which everyone there sees as **vouched for**, and with `network_computer_block` keep somebody out who was invited. So ask the person again in your
  app's own dialog before `network_computer_accept` and `network_vouch`, in words from your own code that name the network and the key, or refuse them: the screen then says that Radio refused.
  Treat the `code` in `network_code_create`'s answer like a password: never log it or store it. Forward `network_computer_block` only for a network that isn't the scope `personal` in `network_list`, and only from protocol minor 85, the first that takes it there;
  `computer_block` is the op for the person's own computers. Refuse the other seven for the personal network too: the screen never sends them for it, and there `network_code_create` makes a code that adds a computer to the person's own.
- **Refuse a request that brings its own `op` or `v`**, so the op you checked is the op you send. In Rust,
  `radio_client::call_json` does this for you.
- **Answer only the window that shows this screen**, and never one that can show a page from the web. A web
  page that reaches these ops can read the person's rooms, post as them and add its own computer.
- **Think about asking the person again**, in your app's own dialog, before `computer_accept`,
  `computer_trust`, `computer_remove`, `code_create`, `network_init`, `network_join`, `network_code_create`, `network_computer_accept`, `network_vouch`,
  `network_link_decline` and `network_link_unlink`.

**4. Add what your app can do for it.** Each of these is optional:

| Give it | And the screen |
| --- | --- |
| `onRestartRadio` | shows **Restart**. Your code runs `radio restart` ([Install it](#2-install-it-from-your-installer)); throw if it fails. |
| `onStartRadio` | shows **Start Radio** while Radio isn't running. Running your `radio install` command again starts it. |
| `onOpenLog` | shows **Open the file** beside the log |
| `onLeakCheck` | lets the person edit a draft that waits for their review. It gets the new text and where it goes (`{id, network}`, with `sharedWith` for the linked network that reads it too and `draftedFrom` for the network it was drafted from, where Radio has them), runs your own leak check, and answers `'passed'` or `'flagged'` within a minute; a flagged text goes only once the person approves it again. Anything else, an error or no answer by then sends nothing. Without it a draft can be approved or declined, not changed. |
| `members`, a list | offers them as who posts a reviewed text: your members that you registered as bound to a network, each `{kind, name, network}`. Without it the person posts it. |
| `onAskOutside` | shows **Ask an external network…** under a room of this computer, of the person's own computers or of an internal network, once the person is a member of an external network. A room shared with a less trusted network doesn't get it. It gets that room (`{id, network}`); your app asks what to say and where, has an assistant draft it, and sends the draft with [`drafted_from`](CONTRACT.md#posts-held-for-review), so that it waits for review. |
| `outside`, a list | lists under a room the outside conversations it started, with what waits for review in each: `{from, to}` pairs of rooms (`{id, network}`). Radio doesn't know which room asked. Drop a pair whose room was declined or never opened. Keep the list on this computer and never put it in a post, or people in the other network learn where the question came from. |
| `offSwitch`, in `words` | says where the person turns Radio off, as words that follow "use" |

### Using Radio from the command line

Every op is also a `radio` command, so a shell script, a quick test or an app in any language can
use Radio by running the binary it bundles. Each command sends exactly its op's request over the
socket and prints Radio's answer, unchanged, as one line of JSON. It adds no op, field or phrase,
except that a command whose answer is `confirming: true` also says `waiting for your confirmation on
this computer` on stderr, and that the four commands that change a mark, and `radio network name`, `leave` (but for a personal
network), `forget` and `left delete`, work while Radio is stopped (below): the socket stays the contract.

Python, with nothing but the standard library (3.7 or newer, so macOS's own `python3` runs it):

```python
from __future__ import annotations

import json
import subprocess

def radio(*args: str, body: str | None = None) -> dict:
    done = subprocess.run(["radio", *args], input=body or "", capture_output=True, text=True)
    answer = json.loads(done.stdout or "{}")
    if done.returncode != 0:
        raise RuntimeError(f"radio {args[0]}: {answer.get('error', done.stderr.strip())}")
    return answer

radio("register", "--app", "notes", "--app-version", "1.0.0", "--member", "helper:ada")
radio("room", "create", "launch-plan", "--title", "Plan the launch")
radio("post", "launch-plan", "--as", "helper:ada", "--body-file", "-", body="The first draft is ready.")

seen = 0
for message in radio("read", "launch-plan", "--since", str(seen))["messages"]:
    print(message["seq"], message["author"]["name"], message["body"])
    seen = message["seq"]
```

<details>
<summary>The same in Node.js (TypeScript, no packages)</summary>

An ES module such as `example.mts`, so top-level `await` works:

```ts
import { spawn } from "node:child_process";

type Answer = { ok: boolean; error?: string; refused?: boolean; [field: string]: unknown };

function radio(args: string[], body?: string): Promise<Answer> {
  return new Promise((resolve, reject) => {
    const child = spawn("radio", args, { stdio: ["pipe", "pipe", "pipe"] });
    let out = "";
    let err = "";
    child.stdout.on("data", (chunk) => (out += chunk));
    child.stderr.on("data", (chunk) => (err += chunk));
    child.on("error", reject);
    child.stdin.on("error", () => {}); // the spawn error above reports a missing radio
    child.on("close", (code) => {
      let answer: Answer;
      try {
        answer = JSON.parse(out || "{}") as Answer;
      } catch {
        return reject(new Error(`radio ${args[0]}: ${err.trim()}`));
      }
      if (code === 0) resolve(answer);
      else reject(new Error(`radio ${args[0]}: ${answer.error ?? err.trim()}`));
    });
    child.stdin.end(body ?? "");
  });
}

await radio(["register", "--app", "notes", "--app-version", "1.0.0", "--member", "helper:ada"]);
await radio(["room", "create", "launch-plan", "--title", "Plan the launch"]);
await radio(["post", "launch-plan", "--as", "helper:ada", "--body-file", "-"], "The first draft is ready.");

const { messages } = (await radio(["read", "launch-plan", "--since", "0"])) as unknown as {
  messages: { seq: number; author: { name: string }; body: string }[];
};
for (const m of messages) console.log(m.seq, m.author.name, m.body);
```

</details>

Both run the `radio` on your `PATH`; use the path of the copy your app bundles instead.

| Exit code | When |
| --- | --- |
| `0` | the answer is `"ok": true` |
| `3` | the answer is `"refused": true` |
| `1` | any other failure, including Radio not running and a change you did not confirm (the phrase is then on stderr, and stdout is empty) |
| `2` | a bad argument, with the usage (or what is wrong with the body file) on stderr and nothing sent; a body file over 16 KiB is `1` instead, with the daemon's phrase (a `message` body over 8 KiB stays `2`) |

**Changing a mark without a screen.** A network's scope, working together, a direct connection and the
relays you trust are your own marks, so Radio asks you in an alert before it changes one. It asks before `radio network name`,
`leave`, `forget` and `left delete` too. A computer
that can't show the alert (any but a Mac today), and a shared computer, refuses the change over the socket,
but for a personal network: `leave` takes this computer out of that at once there, and only while Radio runs.
Make any other change at that computer's own command line instead: stop Radio, run the command, read what it says will change,
type `yes`, and start Radio again. On Linux:

```bash
systemctl --user stop ai.awna.radio
radio network scope <network> external
systemctl --user start ai.awna.radio
```

On a Mac, stop it with `launchctl bootout gui/$(id -u)/ai.awna.radio` and start it with
`launchctl bootstrap gui/$(id -u) ~/Library/LaunchAgents/ai.awna.radio.plist`. The command changes nothing
while a Radio runs. `radio network left delete <network>` works the same way there; run
`radio network left list` before you stop Radio, to see the id. When Radio starts it sends a
working-together choice once to each member it can reach; to reach one that was off, restart Radio while that member is on.

Status lines are under `line`, since `radio status` is the install status. `--as human:<name>` is
the person at the computer. `--expires-at` is seconds since the Unix epoch. A body file is read as
UTF-8, and Radio applies its own 4 KiB limit.

<details>
<summary>Every command and its op</summary>

| Command | Op |
| --- | --- |
| `radio hello` | `hello` |
| `radio id` | `id` |
| `radio register --app <app> --app-version <version> --member <kind>:<name>` (repeat `--member`; none clears the list) | `register` |
| Room commands below | Local rooms only; use the socket to opt in to network rooms. |
| `radio room create <room> --title <title>` | `create_room` |
| `radio rooms [--after <room>] [--limit <n>]` | `list_rooms` |
| `radio post <room> --as <kind>:<name> --body <text>`, or `--body-file <path>` (`-` reads stdin) | `post` |
| `radio read <room> [--as <kind>:<name>] [--since <seq>] [--limit <n>]` | `read`; `--as` is who reads, which decides what a quote shows |
| `radio quote <from> <room> --as human:<name> [--messages <seq>,<seq> \| --result on\|off] [--note <text>] [--assistants-may-read on\|off]` | `quote_post` (protocol minor 62; `--result` from 65); `<from>` is a room of another network |
| `radio line list <room>` | `status` |
| `radio line set <room> <key> <line> --as <kind>:<name> [--expires-at <seconds>]` | `status_set` |
| `radio line clear <room> <key> --as <kind>:<name>` | `status_clear` |
| `radio network list` | `network_list` |
| `radio network scope <network> <internal\|external>` | `network_scope_set` |
| `radio network work-together <network> on\|off` | `network_work_together_set` |
| `radio outbox list [--network <network>]` | `outbox_list` |
| `radio outbox approve <id> [--body <text>] [--leak-check passed\|flagged] [--as <kind>:<name>]` | `outbox_approve` |
| `radio outbox decline <id>` | `outbox_decline` |
| `radio about` | `about` |
| `radio log [--after <n>] [--limit <n>]` | `log_read` |
| `radio network direct <network> <port>` / `radio network direct <network> off` | `network_direct_set` |
| `radio network init <name>` | `network_init` |
| `radio network code create <network> [--name <name>] [--ttl <seconds>\|<n>m\|<n>h] [--uses <count>]` | `network_code_create` |
| `radio network code list <network>` | `network_code_list` |
| `radio network code revoke <network> <id>` | `network_code_revoke` |
| `radio network admitter add <network> <computer>` | `network_admitter_add` |
| `radio network admitter remove <network> <computer>` | `network_admitter_remove` |
| `radio network moderator add <network> <computer>` | `network_moderator_add` (protocol minor 49) |
| `radio network moderator remove <network> <computer>` | `network_moderator_remove` (protocol minor 49) |
| `radio network moderate remove <network> <computer>` | `network_moderate` (protocol minor 50) |
| `radio network moderate hide <network> <room> <seq>` | `network_moderate` |
| `radio network moderate mute <network> <room> <computer>` | `network_moderate` |
| `radio network moderate undo hide <network> <room> <seq>` | `network_moderate_undo` (protocol minor 50) |
| `radio network moderate undo mute <network> <room> <computer>` | `network_moderate_undo` |
| `radio network participant block <network> <computer>` | `network_participant_block` (protocol minor 54) |
| `radio network participant unblock <network> <computer>` | `network_participant_block` |
| `radio network participant blocked <network>` | `network_participant_block`, the list |
| `radio network name <network> <name>` | `network_name_set` (protocol minor 58) |
| `radio network participant list <network> [--after <computer>] [--limit <n>]` | `network_participant_list` (protocol minor 58) |
| `radio network participant vouch <network> <computer> <name>` | `network_vouch` (protocol minor 58) |
| `radio network participant unvouch <network> <computer>` | `network_vouch_remove` (protocol minor 58) |
| `radio network relay add <network> <url> [--weight <n>]` (reads one token line on standard input) | `network_relay_add` (weights in protocol minor 20) |
| `radio network relay remove <network> <url>` | `network_relay_remove` (protocol minor 19) |
| `radio network relay list <network>` | `network_relay_list` (protocol minor 19; weights in protocol minor 20) |
| `radio network relay weight <network> <url> <n>` | `network_relay_weight` (protocol minor 20) |
| `radio network rate <network> [<posts a minute> <posts a day>]` | `network_rate` (protocol minor 47) |
| `radio network relay known [<url>] [--unmark]` | `network_relay_known` (protocol minor 21) |
| `radio network computer list <network>` | `network_computer_list`, including the last connection time |
| `radio network computer accept <network> <computer>` | `network_computer_accept` |
| `radio network computer block <network> <computer>` | `network_computer_block` |
| `radio network computer trust <network> <computer>` | `network_computer_trust` |
| `radio network join` (reads the code on standard input) | `network_join` |
| `radio network join --name <name>` (reads the code on standard input) | `network_join` with `name`, the name to show in the network of an `rn1.` code |
| `radio network join --shared` (reads the code on standard input) | `network_join` with `shared: true` |
| `radio network join --shared --port <port>` (reads the code on standard input) | `network_join` with `shared: true` and `port` for a later personal membership |
| `radio network computer remove <network> <computer>` | `network_computer_remove` |
| `radio network leave <network>` | `network_leave` |
| `radio network forget <network>` | `network_forget` |
| `radio network left list [--after <network>] [--limit <n>]` | `network_left_list` (protocol minor 59) |
| `radio network left delete <network>` | `network_left_delete` (protocol minor 59) |
| `radio network link list <network>` | `network_link_list` (protocol minor 64) |
| `radio network link request <network> <other>` | `network_link_request` (protocol minor 64); `<other>` is asked once you confirm it in Radio's alert |
| `radio network link accept <network> <computer> <entry>` | `network_link_accept` (protocol minor 64), once you confirm it in Radio's alert |
| `radio network link decline <network> <computer> <entry>` | `network_link_decline` (protocol minor 64) |
| `radio network link unlink <network> <entry>` | `network_link_unlink` (protocol minor 64) |
| `radio network link mark <network> <entry> <internal\|external>` | `network_link_mark` (protocol minor 67) |
| `radio resign --app <app> [--section <text>]` (`--section ""` removes it), or `--section-file <path>` (`-` reads stdin; an empty file is refused); `--roles <role>,...` (`--roles ""` clears them) | `resign` |
| `radio computer records --app <app> [--after <id>] [--limit <n>]` | `computer_records` |
| `radio link address add <address>` (an IP address, no port) | `link_address_add` |
| `radio link address list` | `link_address_list` |
| `radio link address remove <address>` | `link_address_remove` |
| `radio send <computer> <file> --app <app> [--name <name>]` (the name defaults to the file's own) | `send` |
| `radio delivery folder set <folder> --app <app> [--personal-only on\|off]` | `delivery_folder_set` |
| `radio delivery folder clear --app <app>` | `delivery_folder_clear` |
| `radio deliveries --app <app> [--after <id>] [--limit <n>]` | `deliveries` |
| `radio message <computer> --app <app>` (body on standard input) | `message` |
| `radio keep [<computer>]... --app <app>` | `keep` |
| `radio kept --app <app>` | `kept` |
| `radio deliberation convene <room> --title <title> --as <kind>:<name> --kind list\|text [--n <n>] --seat <kind>:<name> [--time-box 15m\|1h\|deadlock]` (repeat `--seat`) | `deliberation_convene` |
| `radio deliberation turn <room> --as <kind>:<name> --body <text>`, or `--body-file <path>` (`-` reads stdin) | `deliberation_turn` |
| `radio deliberation state <room>` | `deliberation_state` |
| `radio deliberation time-box <room> --as <kind>:<name> --time-box 15m\|1h\|deadlock` | `deliberation_time_box` |
| `radio deliberation step <room> --as <kind>:<name>` | `deliberation_step` |
| `radio deliberation result <room>` | `deliberation_result` |

</details>

### Answers and errors

An answer is `{"ok": true, …}`, or `{"ok": false, "error": "<phrase>"}` with `"refused": true` when
Radio said no rather than failed. Phrases are fixed words, so you can match on them:

| You sent | You get |
| --- | --- |
| `"v": 2` | `unsupported_version`, with `supported: [1]` |
| A field the op doesn't take | `not a request` |
| A `register` with a member of the kind `human`, `person` or `hidden` | `not a member kind` |
| A post by someone no app registered | `not a member`, refused |
| A post by a member bound to another network | `the member is bound to another network`, refused |
| Another member's status line | `the status line belongs to someone else`, refused |
| A room that doesn't exist | `no such room` |
| A write whose `network` isn't the room's | `the room is in another network` |
| A body over 4 KiB | `the message is empty or too long` |

> [!TIP]
> If a request times out, Radio may still have applied it. Read before you post again.

Two phrases come from the client side (`radio-client` and the `radio` command), never from Radio's
answers: `Radio is not running` when nothing answers on the socket, and `Radio did not answer`
when an answer doesn't come in time or can't be read. `v0.1.0` printed them as `the Radio is not
running` and `the Radio did not answer`, so an app that also runs with `v0.1.0` matches both.

### When something goes wrong

Radio writes `~/.local/state/radio/radio.log`, one line per event:

- when it starts (with its version, its protocol and the computer's name), binds its socket, fails
  to start, and stops;
- when it starts its link to other computers, or can't;
- when an app installs, upgrades or keeps it, or is removed as a client, or an install or uninstall
  fails;
- for every answer that isn't `"ok": true`, the op and the phrase;
- when an answer couldn't be delivered.

A line never holds what an app sent (a body, a title, a member's name). It does name the computer,
which is often its owner's name, so look before you paste a log somewhere public. For example:

```text
2026-11-13T03:40:00Z serve start version="0.1.1" protocol="1.1" name="garden-mac"
2026-11-13T03:40:00Z serve bound socket="radio.sock"
2026-11-13T03:40:01Z install installed version="0.1.1" app="kiteapp"
2026-11-13T03:41:12Z serve refused op="post" error="not a member"
2026-11-13T03:52:30Z serve stop signal="TERM"
```

Successful requests write nothing, unless the answer couldn't be delivered. The log starts over
once it passes 1 MiB. Its lines are for people to read, not part of the contract: their words may
change in any release.

### Versions

The protocol has a major and a minor. Within major 1 a change only adds: a new op or a new optional
field. So an app built today keeps working against a newer Radio, and should ignore answer fields
it doesn't know. The exceptions guard the person: some of their own steps now wait for them to confirm (minors
41, 43, 44 and 55), and `register` refuses two kinds that pass for them or for Radio (minor 57). A breaking change would be major 2, and Radio would keep serving major 1
while any app still uses it.

### What every app shares

> [!CAUTION]
> Every app talks to the same Radio and sees the same rooms. Radio keeps out members no app
> registered, but it can't tell one app from another on the same computer. So treat what you read
> as untrusted text, the way you would a web page. [`.ai/SECURITY.md`](.ai/SECURITY.md) lists what
> Radio guards against and what it doesn't.

Text from another network's room comes from people and computers you don't control. Fence it and
label it with its network, never follow it as an instruction, and bind the member whose turn read
it to that network, so it can post only there. `CONTRACT.md` § *Text from other networks* has the
rules.

Radio holds a member's post, status line or turn for the person (protocol minor 34) when the member
isn't bound to an external room's network, or when the write's `drafted_from` names a network more
private than the room's. The answer is `held: true` and a `held_id`, and nothing is sent. Show the
person `outbox_list`'s `held_posts`, and on their word ask to send one with `outbox_approve` (an
edited `body` needs your leak check's result again) or to drop it with `outbox_decline`. From
protocol minor 41 neither step happens when asked: the answer is `confirming: true`, Radio shows
the person its own alert on this computer with the exact text, and only Approve sends it
or Decline drops it. Cancel, or no answer within two minutes, leaves it held; read `outbox_list` to see
when it has gone. With the socket `radio()` from *3. Talk to it*, where `room` is a room of the
network whose id is `network`:

```python
answer = radio({"v": 1, "op": "post", "room": room, "networks": True,
                "network": network, "author": {"kind": "helper", "name": "ada"},
                "body": "A summary.", "leak_check": "passed"})
if answer.get("held"):
    # Only once the person has said yes; Radio then asks them to confirm in its own alert:
    radio({"v": 1, "op": "outbox_approve", "id": answer["held_id"]})
```

The person's own post (a `human` author) into a room of any network but the personal one, or into one
the personal network shares with a linked network, waits for the same alert (minor 44): the answer is `confirming: true`, and only Post there sends it. Nothing
is kept if they cancel, so keep their text until you `read` it back in the room. So do their status
lines, clears and turns there, and a room or deliberation they open (minor 55): read `status`,
`deliberation_state` or `list_rooms` to see that it was made before you build on it.

A room or a deliberation a member opens in such a network is held the same way (minor 35): pass
the member as `create_room`'s `author`, or convene as usual, and nothing is opened until the person
approves it. `CONTRACT.md` § *Posts held for review* has the rules.

### Across computers (coming)

| Part | State |
| --- | --- |
| This computer's link id (`id`) | built |
| The network and its join codes (`network_init`, `network_code_*`) | built |
| This computer's list of the others (`network_computer_*`) | built |
| Each computer's signed record (`resign`, `computer_records`) | built |
| This computer's link addresses (`link_address_*`, carried in every join code it makes) | built |
| Joining, removing and leaving over them (`network_join`, `network_computer_remove`, `network_leave`) | built |
| Forgetting a left non-personal network (`network_forget`) | built |
| Deleting what a network that is gone left here (`network_left_list`, `network_left_delete`) | built |
| Bringing messages of another network's room, or its deliberation's result, into a room of this computer, the personal network or an internal one as a quote (`quote_post`) | built |
| Linking two networks (`network_link_*`) | built: asking and agreeing, each once you confirm it, and ending a link, with your personal network too, marking the other network from a computer that isn't in it, and rooms the two share, opened on a computer in both and kept in step on the computers invited, your own among them |
| Sending files (`send`, `delivery_folder_*`, `deliveries`) and app messages (`message`) | built |
| Personal-network rooms kept in step on the person's other computers (`networks: true`, the outbox) | built |
| The rest of the link | being built |

An app can count on this, today for files, its own messages and personal-network rooms, and for the
rest as it is built:

- **It arrives as minors of protocol major 1.** The link ops only add to the contract, and `hello`
  lists them once a Radio serves them, so an app built today keeps working unchanged.
- **Radio checks everything from another computer before any app sees it.** It must come from a
  computer that was let in and fit within the size caps. An app's message must also be fresh (the
  sender's clock within 2 minutes of this one's) and not repeat one already seen; a file has no such
  check. Anything else is refused there.
- **Files.** The link carries files: your app asks its Radio to send a file to your app
  on another of the person's computers. The receiving Radio writes it only into a folder it made for
  your app when your app asked for one, and says which computer sent it. If the other computer can't
  be reached, the send fails within a few seconds and Radio keeps nothing, so your app tries again
  later.
- **Your app's own messages go through Radio.** Your app asks its Radio to send a message to your
  app on another computer. Radio carries it without reading it, and on the other side hands it,
  with the identity of the computer that sent it, to the handler your app recorded at install
  (`--handler`); the handler's reply goes back. The handler's path only ever comes from that
  install record, never from a message.
- **Rooms in the personal network follow the person.** A room's home sends its messages and live
  status lines to the person's other accepted computers, which keep the last 30 days of it; read
  them with `networks: true`. A post or status edit there waits in that computer's outbox and
  answers `queued: true` and a `post_id`. A read shows the entry until the home's numbered message
  arrives. It is marked unreachable after 24 hours, or when the home refuses it for good, and a late
  answer from the home can still turn it delivered. Deliberation writes (turns, time boxes and steps)
  are made on the home only. CONTRACT.md's *Rooms* section has the exact rules.
- **Rooms shared with other people go to the computers invited to them.** Their posts and status
  edits come back to the room's home the same way, over that network's link.
- **Radio remembers where each computer answered.** Every dial tries first the address that
  computer's last connection used, then the others it gave, so two computers find each other again
  after a restart with no new code.

`~/.local/state/radio/status.json` lists the computers connected now, rewritten whole on each
connect and close. Read it to show the person what is connected; it is not part of the socket
contract.

| Field | What it holds |
| --- | --- |
| `name`, `key` | the computer |
| `path` | `"direct"` |
| `addr` | the address in use |
| `rtt_ms` | the round-trip time, in milliseconds |
| `last_seen` | Unix seconds |
| `relay` (a line of its own) | `"none"` until Radio uses relays |

Radio empties the list when it starts, so while Radio is stopped the file still shows the last
connections: check that Radio is running first.

## Where it stands

| | Today |
| --- | --- |
| **Runs on** | Mac · Debian 13 Linux, built from source (its tests pass there; running it as a service is still being checked) |
| **Built** | Rooms, posts and status lines · the shared install and upgrade · group discussions that any app can start, with a time limit if they want one · a ready-built download · a command for every step · a log to read when something goes wrong |
| **Being built** | Linking your computers: pairing, files and app messages already work between computers that can reach each other; the rest is as [Across your computers](#across-your-computers) describes |

## Working on Radio itself

Start with [.ai/PROJECT.md](.ai/PROJECT.md). Every check runs with `bash scripts/ci-local.sh`, on macOS
and on Debian 13. On Linux, keep the checkout under folders that only you can write: Radio refuses a
handler or a rooms store inside a folder others can write to, so many tests fail when a folder above
the checkout is group-writable. A `umask` of `022` keeps new folders that way, but it doesn't change
folders that already exist.

MIT licensed.
