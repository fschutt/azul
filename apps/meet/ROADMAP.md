# AzMeet roadmap: recording, transcript, summary, mail

What a meeting leaves behind once it ends: the recording, a transcript made on this computer, a
summary, and that summary sent to the people who were there. The sound of a call is recorded today
(section 1); the picture and what follows from the file are the plan.

## Where it all goes: the meeting's folder

The cloud ruling (durable data are files, per user, in S3; the database only mints rooms and
holds transient state and access links) gives every meeting ONE folder, keyed by its room id:

```
meet/<room id>/meeting.json      the record (exists: link, server, joined, people)
meet/<room id>/chat.jsonl        the chat (exists)
meet/<room id>/recording/        1.wav and 1.json (exist: the sound, who was in it), 2.wav ...; the picture
meet/<room id>/transcript.jsonl  one line per utterance: start, end, speaker, text
meet/<room id>/transcript.vtt    the same as WebVTT, for a player
meet/<room id>/summary.md        the summary, as mailed
```

Today the folder lives under the local data root through azlin-storage's `LocalDrive`
(`store::save`, one save thread). The Azlin storage is the same keys in the user's bucket: an
`S3Drive` (azlin-storage `s3.rs`) with the user's credentials takes the `LocalDrive`'s place; the
keys do not change, so AzDrive browses a meeting's folder like any other.

- A recording goes up after the meeting, on a Thread, through azlin-storage's `transfer.rs` (one
  object between a drive and a local file); the local copy stays until the upload is confirmed.
  Long recordings want a multipart, resumable upload, which `S3Drive` does not have yet.
- The `meet` Worker gets no recording tables: at most an access link (who may read
  `meet/<room id>/`) so the other participants can fetch the summary or the recording.
- `chat.jsonl` is the chat in clear today (the user's own record on this computer; the meeting
  server keeps it only as ciphertext, CRYPTO.md section 8). Before the folder goes to the bucket
  it must be sealed with the device's local key (`crypto::Identity::seal_local`, as
  `meet/rooms.json` keeps its invite secrets) - or a bucket provider reads what the meeting
  server cannot. The same holds for a recording and a transcript.

## 1. Recording

Built (`record.rs`, `record_tape.rs`, `record_run.rs`, `ui_record.rs`; `scripts/azmeet_call_proof.py
--phases record` checks it with three programs):

- "Record this call" in the menu More. Every window shows a red mark with the name of who records, as
  long as it runs, and the system says it when the window is not in front. Everybody is asked; a voice is
  on the tape from a second after its person says yes, and off it again with "Stop recording me" (what was
  said until then stays in the file, and the mark says so). Somebody who joins later hears of it and is
  asked. Who records sees whose window has not shown the mark.
- While somebody speaks who said no or nothing, and for a second after, nobody is on the tape: their voice
  can come back through any microphone of the call, and an echo canceller leaves a rest of it.
- The recorder's own AzMeet leaves the voices out: the others trust that program, as they trust anybody
  who can hear them. A person with another program can always record.
- The page of the room lists the recordings, each with "Open" and "Delete".
- The mix of the voices goes to `<n>.wav` (48 kHz mono 16-bit PCM) on a thread of its own; the header is
  brought up to date each second, so a file that broke off can be played. `<n>.json` says when it began
  and ended and from when to when each voice was in it: the transcript needs no speaker detection.
- Who was not recorded, for how many seconds they spoke, and how much of everybody else is missing because
  of it stands in `<n>.json`, as a comment in the sound file itself, and under the recording on the page of
  the room.

Not built:

- Picture: the active speaker's decoded stream (or this side's camera) through the H.264 encoder that
  exists and azul's `Mp4Muxer`. It writes an H.264 track only (`writeAnnexb`); one playable file needs
  an audio track (Opus or AAC) too.

## 2. Transcript (local)

- A whisper-family model on this computer, never a cloud service by default. Candidates: a pure
  Rust whisper (candle's) or whisper.cpp behind a small crate. The model (base.en or small,
  about 150-500 MB) is downloaded once, on request, into the data root (`models/`), not per
  meeting; the Recording settings say which model and how big.
- Runs on an azul `Thread` after the meeting (or in 30 s chunks during it when the machine is
  idle enough): per origin, 16 kHz resampled, timestamps merged into `transcript.jsonl` with the
  speaker's name from `meeting.json` / the peer records.
- The window shows progress in the meeting's entry ("Transcribing, 40 %"); the transcript opens
  in a reading pane.

## 3. Summary

- Input: the transcript and the chat. Output: `summary.md` - decisions, action items with owners,
  open questions.
- Local first (a small instruction model on the same Thread machinery as the transcript); an
  optional cloud model through the Azlin Worker, off by default, named in the settings with what
  leaves the machine.

## 4. Mail the summary

- AzMail owns sending: `libs/mail-core/src/send.rs` (`send_mail`: micromail's MIME builder,
  the outbox `<AzMail folder>/<account>/outbox/<id>.eml` + `<id>.json`, DKIM, the routes, filing
  in Sent).
- AzMeet hands a message to that outbox (the file contract, as everything else between the
  apps) rather than speaking SMTP itself; AzMail delivers it on its next send. Sharing the
  builder needs `send.rs` reachable from AzMeet: either the outbox format documented as a
  contract, or `send` split out of the azul-mail app crate into a small library crate.
- Recipients: the people of `meeting.json` have names only. Their addresses come from the
  meeting's calendar event (AzCalendar invitees) or AzContacts; the "Send summary" dialog shows
  them and lets the user edit the list before anything is queued.

## Client health (TODO, not built)

azlin-appkit's `client_health` (AzDrive uses it already) makes one number from 0 to 100 out of
this computer's power, battery, temperature and network (azul's `sensor` module: `PowerState`,
`BatteryState`, `NetworkState`, which read no identifier at all): 100 a desktop on mains power
and a free network, lower on battery, in Low Power Mode, hot, on a metered network or a phone's
hotspot, 0 offline. The weights are in `azul-appkit/src/client_health.rs`.

AzMeet could use it in two places. Neither changes the protocol in this step; the rule for both
is that only the `u8` ever travels to a peer, never its parts (on battery, the level, the
temperature, what the network costs):

- Who relays. Today `routes::Sync` carries an `on_battery` bit (set only by `AZMEET_ON_BATTERY`)
  that `capacity_of` hands to `IrohLoadBalancer` as `IrohPeerCapacity::on_battery`. The
  integration point: replace that bit by the sender's client health in the `Sync` message (one
  byte, a new wire version), read it from `Device::query()` in `refresh_sync`, and let the load
  balancer prefer healthy peers as backbone parents (a peer under about 40 forwards nobody's
  media; `IrohPeerCapacity` would take the number instead of the bit).
- Which video quality to offer. This side's own health caps the largest rendition it encodes
  (`rate::RateControl`'s ceiling): under about 40 only the smallest rendition asked for, under
  about 80 not the stage's largest one. This needs no wire change at all: it stays on this
  computer, so it can come first.

## Order of work

1. The consent control message and the "Recording" indicator (RED test in `audio.rs` first).
2. `audio.wav` + `recording.json` on a Thread; `video.mp4` through `Mp4Muxer`.
3. Upload of the meeting folder to the S3 drive once the user's storage is set up.
4. The transcript on a Thread, the model download.
5. The summary; then the outbox hand-off to AzMail.
