---
slug: events/media
title: Media Playback
language: en
canonical_slug: events/media
audience: external
maturity: wip
guide_order: 69
topic_only: false
short_desc: Driving audio and video nodes, now-playing metadata, OS media keys and system audio
prerequisites: [hello-world, events, events/callbacks]
tracked_files:
  - layout/src/callbacks.rs
  - core/src/audio.rs
  - core/src/dom.rs
default-search-keys:
  - CallbackInfo
  - PlaybackState
  - NowPlayingInfo
  - MediaControlRequest
  - media_play
  - media_seek
  - set_now_playing
  - get_media_position
---

# Media Playback

`Dom::create_audio(aria)` and `Dom::create_video(aria)` (or `create_audio_no_a11y()` / `create_video_no_a11y()`) construct media nodes controlled from callbacks via `CallbackInfo`.

## Introduction

Each media node maintains its own playback state, addressed by `DomNodeId`. Multiple audio and video nodes on a page operate independently.

## Transport

```rust,ignore
info.media_play(node);
info.media_pause(node);
info.media_toggle(node);                 // whichever is the opposite
info.media_seek(node, 42.0);             // seconds, absolute
```

Reading back:

```rust,ignore
let playing  = info.is_media_playing(node);
let at       = info.get_media_position(node);   // seconds
let total    = info.get_media_duration(node);
let state    = info.get_media_state(node);      // OptionPlaybackState
```

`is_media_playing()` returns a boolean; `get_media_state()` returns `OptionPlaybackState`, a struct with `position_s`, `duration_s`, `volume`, `playing` and `muted`.

## Volume

```rust,ignore
info.media_set_volume(node, 0.5);   // 0.0 ..= 1.0
info.media_set_muted(node, true);
```

Mute state is stored independently from volume level (`get_media_volume()` and `is_media_muted()`), so toggling mute preserves the previous volume.

## Driving a custom source

When pushing decoded frames from application code, advance the node clock with `CallbackInfo`:

```rust,ignore
info.media_set_duration(node, total_seconds);  // once, when known
info.media_advance(node, dt);                  // per frame
info.media_report_error(node);                 // decode failed
```

`media_advance(node, dt)` increments playback time by a delta; `media_report_error(node)` transitions the node to an error state for UI and accessibility reporting.

## Telling the OS what is playing

```rust,ignore
info.set_now_playing(now_playing);
```

`set_now_playing` publishes metadata to the OS media integration (macOS Now Playing, Windows SMTC, Linux MPRIS).

Incoming hardware or lock-screen media key events arrive as requests:

```rust,ignore
if let Some(req) = info.get_media_control_request().into_option() {
    // play / pause / next / previous / seek, from a headset button
    // or the keyboard's media keys
}
```

Ignore unsupported requests (such as `Next` on the last track) without altering playback.

## System audio

`is_system_audio_active()` reports whether another application is playing audio, and `get_system_audio_change()` reports audio focus transitions. `set_system_audio_takeover(true)` requests primary audio focus.

## More methods

**Transport** - `media_play`, `media_pause`, `media_toggle`, `media_seek`, `media_advance`.

**State** - `is_media_playing`, `get_media_state`, `get_media_position`, `get_media_duration`, `media_set_duration`, `media_report_error`.

**Volume** - `media_set_volume`, `get_media_volume`, `media_set_muted`, `is_media_muted`.

**OS integration** - `set_now_playing`, `get_media_control_request`, `is_system_audio_active`, `get_system_audio_change`, `set_system_audio_takeover`.
