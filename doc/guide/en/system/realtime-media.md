---
slug: system/realtime-media
title: Realtime Media
language: en
canonical_slug: system/realtime-media
audience: external
maturity: beta
guide_order: 124
topic_only: false
short_desc: Camera/mic capture, audio playback, and streaming A/V frames to a peer (the azul-meet pattern)
prerequisites: [events/callbacks, data/background-tasks]
tracked_files:
  - layout/src/widgets/capture_common.rs
  - layout/src/widgets/microphone.rs
  - core/src/audio.rs
  - core/src/video.rs
  - dll/src/desktop/extra/audio/mod.rs
  - apps/meet/src/main.rs
last_generated_rev: 754b7f00e088960c14db598f64fa200dacc28bf1
generated_at: 2026-05-21T00:00:00Z
default-search-keys:
  - MicrophoneWidget
  - AudioSink
  - OnAudioFrameCallback
  - AudioFrame
  - VideoFrame
  - CameraWidget
  - VideoEncoder
  - VideoDecoder
  - backend_name
---

# Realtime Media

## Introduction

Camera, screen, and microphone capture widgets manage capture worker threads and deliver frames through callbacks on your `RefAny` state; `AudioSink` plays `AudioFrame` data you feed it. Both are transport-agnostic (see [architecture](../architecture.md)): serialize captured frames into your own network or IPC transport and play received frames on the other side.

## Capturing video frames (camera / screen / video)

[`CameraWidget`](https://azul.rs/ui/widgets/#w-CameraWidget), [`ScreenCaptureWidget`](https://azul.rs/ui/widgets/#w-ScreenCaptureWidget), and [`VideoWidget`](https://azul.rs/ui/widgets/#w-VideoWidget) invoke `on_frame` (`set_on_frame` / `with_on_frame`) for each decoded RGBA [`VideoFrame`] while mounted:

```rust
let camera = CameraWidget::create(CameraConfig::default())
    .with_on_frame(state.clone(), on_video_frame)
    .dom();

extern "C" fn on_video_frame(mut data: RefAny, _info: CallbackInfo, frame: VideoFrame) -> Update {
    if let Some(mut s) = data.downcast_mut::<MyState>() {
        // frame.bytes is RGBA, frame.width x frame.height. Save it, run it
        // through an effect, or encode + send it (see "Streaming frames to a peer").
        s.last_frame_bytes = frame.bytes.len();
    }
    Update::RefreshDom
}
```

The widget displays a preview texture while exposing raw frames to your callback.

### One capture, many sizes (consumers)

Register sized consumers with `FrameConsumer::create(id, width, height)` so capture runs once at the maximum required resolution and scales down per consumer off the UI thread:

```rust
// "Client Bob wants 500x200; the local preview is 100x200": the camera is
// opened at 500x200 and each frame is sampled twice, from one capture.
let camera = CameraWidget::create(CameraConfig::default())
    .with_consumer(FrameConsumer::create(BOB, 500, 200))
    .with_on_consumer_frame(state.clone(), on_consumer_frame)
    .dom();

extern "C" fn on_consumer_frame(mut data: RefAny, _info: CallbackInfo, cut: ConsumerFrame) -> Update {
    // cut.consumer.id tells you who this is for; cut.frame is RGBA at
    // cut.consumer.width x cut.consumer.height.
    if cut.consumer.id == BOB {
        send_to_bob(&cut.frame);
    }
    Update::DoNothing
}
```

`ScreenCaptureWidget` supports `FrameConsumer` scaling alongside display/window selection and self-window exclusion. Per-consumer scaling uses vImage on macOS and `image_scale` elsewhere.

## Capturing audio (microphone)

[`MicrophoneWidget`](https://azul.rs/ui/widgets/#w-MicrophoneWidget) starts audio capture while mounted and passes interleaved `f32` [`AudioFrame`] buffers to `on_frame`:

```rust
let mic = MicrophoneWidget::create(AudioConfig { sample_rate: 48_000, channels: 1 })
    .with_on_frame(state.clone(), on_audio_frame)
    .dom();

extern "C" fn on_audio_frame(mut data: RefAny, _info: CallbackInfo, frame: AudioFrame) -> Update {
    if let Some(mut s) = data.downcast_mut::<MyState>() {
        s.captured += frame.frame_count();
    }
    Update::RefreshDom
}
```

## Playing audio (`AudioSink`)

`AudioSink::open` creates an audio output handle kept in application state:

```rust
let sink = AudioSink::open(AudioConfig { sample_rate: 48_000, channels: 1 });
// ... later, for each frame you want to hear:
sink.play(frame);            // queues the samples to the output
// sink.is_open(), sink.frames_played(), sink.close()
```

## Streaming frames to a peer

Serialize captured frames into bytes in `on_frame`, send them over your transport, and deserialize received bytes into `AudioSink::play` or image updates:

```rust
// on_frame: capture -> serialize -> send over your transport
let bytes = frame_to_bytes(&frame);
s.transport.send(s.peer.clone(), bytes);

// recv (Timer tick or worker): receive -> deserialize -> play
while let Some(bytes) = s.transport.poll_recv() {
    if let Some(frame) = bytes_to_frame(bytes.as_ref()) {
        s.sink.play(frame);
    }
}
```

For large video keyframes encoded via `VideoEncoder`, chunk encoded packets to fit your transport's MTU and reassemble before decoding.

### The transport seam

Capture and playback expose frame callbacks and sinks without prescribing a network transport, so you can connect your own datagram, QUIC, or WebRTC transport (`Iroh`, custom sockets, or loopback).

## Putting it together: the azul-meet pattern

`apps/meet/src/main.rs` connects a `MicrophoneWidget`, serialization/deserialization, a polling `Timer`, and `AudioSink::play` in a loopback configuration on one host.

## What is on-device

- **Capture** (camera, screen, microphone): `AVFoundation` / `ScreenCaptureKit` / `AVAudioEngine` on Apple; `Camera2` / `MediaProjection` / `AAudio` on Android; desktop software stand-in sources for headless/desktop testing.
- **Audio output** (`AudioSink`): `rodio`/`cpal` on desktop; `AVAudioEngine`/`AAudio` on mobile.
- **Video codecs** (`VideoEncoder` / `VideoDecoder`): `VideoEncoder::open(w, h, h265, bitrate_kbps)` -> `encode(frame, force_keyframe)` -> `recv_packet() -> OptionU8Vec`; `VideoDecoder::open(h265)` -> `decode(bytes)` -> `recv_frame() -> OptionVideoFrame`. `VideoEncoder::backend_name()` reports `gpu-video` (Vulkan Video) on Linux/Windows, `VideoToolbox` on Apple, or `MediaCodec` on Android.

## Testing without hardware

`layout/tests/synthetic_events.rs` injects synthetic sensor, gamepad, location, audio, and video events into the layout managers without hardware devices. See [e2e-testing](../debugging/e2e-testing.md).

## See also

- [callbacks](../events/callbacks.md): callback model and `RefAny`.
- [background-tasks](../data/background-tasks.md): `Thread` APIs.
- [timers](../animations/timers.md): polling transport queues.
- [Mobile](../deploying/mobile.md): iOS and Android builds.
