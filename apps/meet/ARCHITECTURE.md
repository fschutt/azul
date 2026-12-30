# AzMeet: how the pieces fit

AzMeet is built so that the only server it needs knows as little as possible. The people in a
meeting talk to each other directly over iroh (QUIC between their devices). A small meetings
service lets them find each other and remembers which rooms exist and who belongs to them. An
iroh relay carries a connection only when two devices cannot reach each other directly. Whoever
records a meeting keeps the recording and its transcript in their own storage.

```text
          meetings service                          iroh relay
   rooms, members, keys, call tickets       (only when no direct path forms)
            ^          ^                          ^            ^
   signed   |          |   signed                 |  encrypted |
   requests |          |   requests               |  packets   |
            |          |                          |            |
        device A <==================================> device B
                 media, presence (chat next: see "Next steps")
                 directly, or passed on by other participants
```

The cryptography (device keys, invite secrets, room keys, what each request carries) is written
down in `CRYPTO.md`. This file is about who carries what.

## The meetings service

The meetings service is a small HTTP API (the `meet` service; its code lives outside this
repository, and AzMeet's tests run against an in-memory copy that keeps its rules, `chatroom.rs`).
Settings > Meetings names its address ("Meetings service"); the shared Azlin config names it as
`endpoints.meet`.

It is meant to be dumb: it stores records it cannot read and checks signatures it can check, and
nothing else. It never holds a key that opens a message, a name or a room key, so a copy of its
database tells an attacker that rooms exist, when, and which device keys are in them, but not
what anyone said or who they are by name.

What it must keep, because no device can stand in for it:

- **Room existence**: a room's id, its short code, its public invite key (which proves that a
  device holds the link without showing the link), its kind (a meeting or a chat room) and its
  schedule (start and end).
- **Membership**: each member's signed public record (its X25519 key, its name sealed with the
  link's key), knocks and admissions, joins and leaves. A device that comes online later must be
  able to read who is in a room even when nobody else is online.
- **Rendezvous**: while a call runs, each participant's signed iroh ticket (how to reach its
  device). This is how participants find each other; the tickets expire on their own.
- **Room keys**: the sealed copies of each room key, one per member, as small ciphertext records.
  They stay on the service so that a member who was offline while the members changed still gets
  the new key when it comes back. The service cannot open them.

What it keeps today and will stop keeping: the chat, as ciphertext, numbered in the order it
arrived. The chat moves onto the peers (see "Next steps").

Why so little: every byte the service keeps is a byte that can leak, be subpoenaed or go down
with the service. Media never touches it, and once the chat leaves it too the service is a single
small database behind a handful of endpoints.

## What goes peer to peer

Everything a call carries goes between the devices over iroh, which encrypts every connection:

- **Media**: each participant's audio (Opus or 16-bit PCM, 20 ms packets), camera and screen
  (H.264 where an encoder works, JPEG otherwise), in the renditions the viewers ask for.
- **Presence inside a call**: mute, deafen, the raised hand and the reactions, what each device can decode, its uplink and the
  tiles it shows (the capacity report every participant sends every two seconds and on every
  change). Who is in the call at all comes from the rendezvous tickets on the service.
- **Chat**: in a call, each message also goes to the peers directly (kind `8`, passed on by
  every peer that has not seen it), so it arrives without the service; the service still keeps
  and numbers the ciphertext until every client speaks the next wire version (see "Next steps").

A device only dials, and only keeps a connection to, an endpoint whose ticket a member's device
signed, so the service cannot slip a stranger into a call.

## The relay, and how peers route for each other

iroh first tries a direct path between two devices (including hole punching through NAT). When
none forms, the connection goes through a relay, which forwards QUIC packets it cannot read.
Settings > Meetings offers these relays ("iroh relay"):

- **Default**: n0's public relays, the ones iroh ships with.
- **Custom**: a company's own relay, by its address, for networks that must not leave the company.
- **Azlin**: Azlin's own relay at `https://connect.azlin.io`, while it answers: AzMeet asks its
  `/healthz` once each time the settings are opened (`azlin_relay.rs`), and never before.

Every profile of the shared Azlin config uses n0's public relays until Azlin's relay is hosted;
Azlin's relay is then the trial and production profiles' default. A choice made in the settings is
saved in `meet/settings.json` and counts
over the shared config (`endpoints.relay`: `default`, `azlin`, or an address); `--relay`
overrides both for one run. "No relay" is not offered: `--relay off` exists for tests, and a
meetings service on the same computer means a local test and no relay as well. Changing the relay
binds the device's iroh endpoint anew, so it can only be changed outside a meeting.

The endpoint is bound when the first thing that needs it starts, not when the app starts: a meeting entered, a room's view opened,
the direct-call screen opened or a direct call dialed (`connection::ensure_endpoint`). The start screen and the settings need none
and say nothing about one. A bind starts the engine's network: on iOS and macOS the system asks about the local network then, and on
Android the activity does not exist yet in the library's constructor (the engine answers "the Android context is not ready", which
is tried again every second, 20 times, from the room tick). The rooms bind without the engine's local-network discovery: the meeting
server's peers list gives each peer's ticket, which carries its direct addresses and its relay, so nothing is announced or browsed. The
direct-call screen binds with it (or binds again with it when nothing is connected): a call by a bare id finds the peer by its key on
the local network. With no relay at all the endpoint always looks there: it is the way peers find each other (`lan_for`).

A consequence that is accepted: a computer that has not bound yet cannot be called. An incoming direct call rings only after the
direct-call screen was opened once in this run, or a meeting entered, or a room's view opened (the endpoint listens from then on): a
lobby that nothing has opened listens to nobody, which is what keeps the system's questions (camera, microphone, local network) away
from the first screen.

Small rooms are a full mesh: up to the mesh cap (4 today, 8 in the design) everyone sends to
everyone. Above it the best-connected participants (by the capacity reports) form a backbone.
Every other participant sends its media once, to its backbone parent, and receives everything
from it; backbone peers pass what they get on to their own leaves. Every device computes the
same plan from the same reports, so nobody coordinates it. A stream takes at most three hops,
and a forwarder passes on only the renditions someone below it shows. A participant on battery,
or one that opted out of forwarding, is ranked last for the backbone. The rules and the
wire format are in `routes.rs`.

## Recording and transcripts

The sound of a call is recorded, of everybody who says yes; the file stays on the recorder's computer (`ROADMAP.md` section 1). The picture, a transcript of the file and the upload are not built; this is how they are meant to work. The live transcript, which does not need a recording, is built (see below).

The red strip at the top says who records. When there is no room for all of them, it shows the first
names and a number ("Ada, Carl (1398f62c6d) and 2 more"), so no name stands there without the id
that a direct call puts behind it. A name with an id ends before its first bracket there, and a wide
one is cut; the id never is (`ui_record.rs`, `widest`). A screen reader says all names in full.

- Whoever records does all of it on their own device: they tell every peer that they record
  (each window then shows it), write the audio (each participant's stream is separate already,
  so the transcript needs no speaker detection) and the active speaker's video.
- The transcript is made on the recorder's computer with a local speech model, never a cloud
  service by default.
- The recording, the transcript and a summary go into the meeting's folder in the recorder's own
  Azlin storage (`meet/<room id>/`), sealed with the device's key before they leave it. The
  recorder uploads them; the meetings service stores none of it. Other participants get at most
  an access link to read that folder.

## The live transcript of a call

Built. One device writes the transcript of a call, on its own computer.

- Nobody's voice is written unless that person agreed on their own device. The setting "Let others
  transcribe my voice" is off at first. A room asks once ("Allow" or "Not now"), and the answer is
  kept for the room. An agreeing device sends one byte to its peers: kind 10 for yes, 11 for no
  (`transcript.rs`). An AzMeet that does not know the kinds drops them and keeps the connection.
- The consent reaches only the peers a device is connected to, as the mute state does. A voice that
  arrives through a forwarder, from a peer this device has no connection to, is not written.
- The sound of an agreeing voice goes to a speech stream (`SpeechSession::start_feed_stream`), one
  feed per voice, one thread and one engine for all of them (`transcribe.rs`). The tap is in
  `receive_audio` for the others and in `send_audio` for the person's own voice (after the echo is
  removed). A voice that did not agree never reaches a feed.
- The built-in recognizer is the only one that takes pushed sound. A public build ships without it.
  Then the call says "No speech recognition engine available on this device" and goes on.
- The call's timer takes the finished utterances out and writes `meet/<room id>/transcript.jsonl`
  whole on the save thread after each line. A call that goes on after a pause continues the file.
- The banner at the top of the call says that transcription is on and whose voices are in it. The
  captions button of the bar and the tools panel start and stop it; the last lines stand over the bar
  as captions.
- "Write notes" in a room's view reads the transcript and the chat on a thread, picks the key
  sentences (`notes.rs`) and writes `meet/<room id>/notes.md`. It runs after a call, never during
  one: while a call is live the button is off and says why. A call that begins stops a run that
  goes on (a stop flag the thread reads between its steps), and the notes written before stay.
  Without a model on the device the key sentences are written, under the footer that says no
  model picked them.

## Chat history when nobody else is online

There is no always-on peer. A message written while no other member is online waits in the
sender's outbox and goes out on the next connection. For a recorded meeting the chat is part of
what the recorder keeps in their storage, next to the recording and the transcript.

## Direct calls

A direct call reaches one other computer by its iroh address, with no meetings service at any
point. It is not practical for meetings - there is no room, no link and no history - but it shows
that two AzMeets can find each other with nothing in between, so it stays small and tucked away,
like AzMail's direct sending: a "Direct call..." button in Settings > Meetings with a plain note on
what it means (`direct.rs` is the protocol, `direct_call.rs` wires it to the endpoint and the
window).

- **Your address.** The screen shows this computer's iroh address as text to copy and as a QR
  code, in one of two forms, said plainly next to the switch: "With direct addresses" (the
  default: the full ticket, faster, but it shows your IP addresses to whoever has it) or "Without
  IP addresses" (the endpoint id and the relay). A ticket too long for a QR code is there as text
  only.
- **Without IP addresses** is about the whole endpoint, not about the text on the screen: iroh tells
  the other side of every connection all IP addresses of the endpoint as soon as the connection
  stands, before anybody answers a call. So the endpoint is made anew without IP transports
  (`IrohConfig::with_relay_only`): it has no UDP socket and knows no address of its own, and
  everything goes through relays, in both directions, meetings too. The choice stays after a
  restart. It costs speed, a new endpoint id (an address given out before is gone) and the local
  network: a bare endpoint id cannot be called. It cannot change while a connection is open. It
  needs a relay; without one nothing is bound, and the window says so. The meeting server and the
  relays see the IP addresses.
- **Only relays it knows.** An iroh endpoint connects to every relay that an address names, so
  whoever runs a relay and writes it into an address would learn the IP address of everybody who
  dials it. The address of a person brought into a call is even written by somebody else. Without IP
  addresses, AzMeet therefore connects to the relays it knows: iroh's public ones, Azlin's, the one
  it uses itself and the one that the shared Azlin config names. Nothing in an address, a ticket or
  a message adds one to them. Every dial goes through one function (`relays::dial`), which reads the
  address before anything is sent (`IrohEndpoint::unknown_relays_in_ticket`). In a direct call the
  window asks: "Carl uses the relay relay.example.com. Its operator will see your IP address.", with
  Connect once and Cancel; the yes is for one dial, and for a person brought in it comes after
  "Admit". In a meeting nobody is asked: that member stands in the people list as not connected,
  with the relay as the reason, and the others are dialed. The other way round nothing is asked:
  whoever dials this side comes through this side's own relay.
- **Calling.** A field for the other person's address and a Call button (Cancel while it rings).
  AzMeet dials it over iroh with the configured relay (any of the three; with `--relay off`,
  direct addresses only) and, once connected, says hello: its name and its own ticket. A call
  nobody takes within 45 seconds is given up.
- **Being called.** An incoming direct call is never accepted by itself: a connection from an id
  nobody expects waits for its hello (ten seconds at most), then AzMeet shows a prompt over every
  screen with the caller's name, Accept and Decline, and sixteen safety words, picked from a list
  of 256 words by the digest of both endpoint ids (CRYPTO.md, "The safety words of a direct call").
  Both people read them to each other: the same words on both screens mean that nobody stands
  between the two, and the voice says who it is. While AzMeet is in a meeting of the meetings
  service, a direct call is answered "busy". Calls arrive only while AzMeet runs.
- **Keys.** The iroh connection is already end-to-end encrypted and authenticated by both
  endpoint ids, so the media needs no room key and nothing from a server. Chat in a direct call
  waits for chat over the peers and then uses the same records.
- **More than two.** Whoever takes a third person into a call hands them the roster (everyone
  else's id, name and ticket) and tells the others to expect them. Each of the others sees "Ben
  wants to bring in Carl" with the safety words, Admit and Decline, and the newcomer is asked the
  same about each person of the roster. Nothing is dialed before the yes, and a connection that
  comes earlier waits without hearing anything. Once the person at a computer said yes, it says so
  on the connection between the two, with the name of its person and its own ticket (`joins`). The
  two are in the call with each other when both said it. From then on that ticket is the person's
  address, and not the one in the roster, which can lead through a relay of whoever wrote it: who
  comes into the call later gets the person's own. A call has at most eight others, and the people
  in it can ask about eight newcomers at most, so no program in a call can have this computer
  dial address after address. The id and the address of a person come from somebody else, so
  nobody is asked about, called or kept in the list before the address was read and names that id
  (`reachable.rs`; the same for hello and accept).
- **Names and words.** A name is what a person claims. The name in the roster is a hint of the one
  who brings somebody, and is shown in the question only until the newcomer says their own. If that
  is another name than the one Ada said yes to, she is asked again. So Ben is trusted with one
  thing: that his friend is who he means. He can bring in Dora and call her Carl, and Dora can call
  herself Carl too. The safety words do not show that: Dora's are the same on both screens as well.
  They show that nobody stands between the two, and the voice shows whether it is Carl. They belong
  to two people, not to the call: the line that says who came in has the words with that person,
  and the list of people shows the words with each of them ("Show safety words"). Two people with
  the same name, or one with the name of this computer's person, are shown with the beginning of
  their endpoint id behind it (`direct::same_name`). A name with brackets always is
  (`direct::needs_id`), so nobody can write an id of their own there. So is a name with a blank sign
  that takes up room (U+2800, U+3164), which would push the rest of the name out of a tile.
  Letters that look alike count as the same ones (`azlin_lookalike::NameAsRead`): a Cyrillic "a"
  in "Carl", or a capital "I" for the "l". Accents do not count either, so "Zoë" and "Zoe" get their
  ids in a call that has both. Alone, "Zoë", "Иван" and "Jürgen" stand as they are.
- **Recent calls.** The screen lists the last ten direct calls (who, when, which way) with Call
  again; they are kept in this device's settings (`meet/settings.json`, `direct_calls`), never
  sent anywhere. An id that stood behind a name in the call stands there too. It is kept with the
  call (`direct::Mark`), as nobody knows later who else was in it. Two people with one name who were
  each alone in their call stand with their ids in the list too, so that Call again calls the
  right one.

On the wire every direct-call message is a reliable iroh message of kind `9` (next to the media
kinds; `8` is kept for chat records): the kind byte, a version byte, then JSON - `hello {name,
ticket}`, `accept {name, ticket}`, `decline {busy}`, `roster {peers}`, `expect {peer}`, `joins
{name, ticket}`. A message of another version, or one that does not read, ends the connection it came on,
and the window says that the other AzMeet is a different version. A taken
call puts the room session into the call stage with no room behind it: the call screen, the
routing and the media run per connection as they do in a meeting, and nothing is announced,
polled or left on a meetings service.

## Next steps

Decided, built one at a time after an integration build, because each step needs compiled tests:

1. **Chat over the peers.** The chat travels like the media, so the meetings service no longer
   stores messages (room keys stay on it, see above). The record and the checks do not change:
   only who carries the record does. In order, with what is built marked:
   1. *(built)* A reliable iroh message of kind `8`, next to the media kinds: the kind byte, a
      version byte, then the JSON of exactly the signed, sealed record the service gets
      (`{room, id, key_id, sender, body, sig}`, `chatroom::ChatRecord`). A receiver checks it as
      it checks what the service returns: the signature over the room, the id, the key and the
      body; the sender a member it knows who held that key; the seal. A record that fails is
      counted unreadable and dropped; one whose key has not arrived yet waits, as a synced
      message does.
   2. *(built)* `ChatRoom::peer_records` hands out this device's messages sealed for the peers
      (each once, as soon as a key for the current members is held), and `ChatRoom::take_record`
      takes one from a peer through the same checks as a synced message. Taking it says whether
      it was new here.
   3. *(built, simpler than the routing trees)* A device sends its records to every peer it is
      connected to; a peer that takes a record new to it passes it on to every other peer it is
      connected to, and drops a repeat (the room's set of message ids it has seen). Each record
      crosses each connection at most twice, whatever the routing plan, so a member who reaches
      the others only through a backbone peer still gets it. Records are small; the routing trees
      stay for the media.
   4. While the service still numbers messages, both carry each message: a record from a peer is
      listed at once, unnumbered, after the numbered ones, counted unread until the chat is read;
      the service's copy (same id) numbers it later and is not listed twice. Ordering by `(time,
      id)` replaces the service's numbers when the service stops carrying messages (step 7).
   5. *(built)* History: on connecting, two peers exchange the ids of the newest records they
      hold for each shared room (kind `9`, `ChatHave`: the newest 200 ids, and the time they start
      at when a device holds more), and each sends the other what it lacks, newest first, at most
      100, so a device catches up from whoever is online. A room keeps the sealed records of the
      newest 500 messages it opened to hand on: it cannot seal another device's message itself.
   6. *(built)* Chat rooms between calls: the room view announces a chat-only ticket on the
      rendezvous (as a call does, `"chat_only": true`) and connects to the members online - a
      call's participants too, which connect to a chat-only viewer for the chat alone and never
      count it as one of the call. These connections carry only chat records and history lists;
      with nobody online, a message waits in the sender's outbox (`chat_link.rs`).
   7. *(built in the client)* The wire version moves (`azmeet/5`; a device registers with
      `"wire": 5`), messages are ordered by `(time, id)`, and once every client speaks it the
      service drops its message endpoints and table: a room then says `chat: "peers"` and a
      message posted to it is gone (410), and a device posts none any more - its messages reach
      the peers alone. The service side (recording each device's wire version, the switch) is the
      meet Worker's. Version 2 of the keys and records (`CRYPTO.md`, section 12) moves the name to
      `azmeet/6` and the wire to 6. A peer of `azmeet/5` is refused, not downgraded to.
2. **Recording, transcript, summary** (see "Recording and transcripts").

## Open

- **Removing a member, a consistent roster**: see `CRYPTO.md`, "Limits and what is not done".
