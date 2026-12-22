//! What a call proof reads of a running participant: the answer of the `azmeet_call_report` op (a
//! script asks over the debug server; nothing here changes the call).
//!
//! A proof run starts two to four AzMeet processes on one computer, each with its own test pattern
//! and its own pitch (`--tone-hz`), and asks every one of them what it saw of the others: who is
//! connected and over which path, how many pictures of which size came from whom, what pitch and
//! level the audio of each origin had when the playout took it, who is muted or has the camera off,
//! how many bytes each connection carried, and when each of these first happened. The times are
//! milliseconds since this participant entered the call.

use super::*;

use std::time::Instant;

/// What this side saw of one video stream of one peer (a track in one rendition).
#[derive(Default)]
pub(crate) struct VideoProof {
    packets: u64,
    bytes: u64,
    /// Distinct `frame_no`s seen: a frame is cut into packets or sent again as a keyframe.
    frames: u64,
    last_frame_no: Option<u32>,
    first_at: Option<Instant>,
    last_at: Option<Instant>,
    pictures: u64,
    first_picture_at: Option<Instant>,
    last_picture_at: Option<Instant>,
    /// The size of the newest picture, in pixels.
    size: (u32, u32),
}

/// What this side saw of one peer.
#[derive(Default)]
pub(crate) struct PeerProof {
    connected_at: Option<Instant>,
    audio_frames: u64,
    first_audio_at: Option<Instant>,
    last_audio_at: Option<Instant>,
    video: BTreeMap<(u32, u16), VideoProof>,
}

/// What this side saw of every peer, by the peer's key in the routing plan.
#[derive(Default)]
pub(crate) struct Proof {
    peers: BTreeMap<u64, PeerProof>,
}

impl Proof {
    fn peer(&mut self, key: u64) -> &mut PeerProof {
        self.peers.entry(key).or_default()
    }

    /// The peer `key` joined the call.
    pub(crate) fn connected(&mut self, key: u64) {
        self.peer(key).connected_at.get_or_insert_with(Instant::now);
    }

    /// A frame of the peer's audio arrived.
    pub(crate) fn audio(&mut self, key: u64) {
        let now = Instant::now();
        let peer = self.peer(key);
        peer.audio_frames += 1;
        peer.first_audio_at.get_or_insert(now);
        peer.last_audio_at = Some(now);
    }

    /// A packet of the peer's video arrived: `bytes` of payload of frame `frame_no`.
    pub(crate) fn video_packet(&mut self, key: u64, track: u32, height: u16, frame_no: u32, bytes: usize) {
        let now = Instant::now();
        let video = self.peer(key).video.entry((track, height)).or_default();
        video.packets += 1;
        video.bytes += bytes as u64;
        if video.last_frame_no != Some(frame_no) {
            video.frames += 1;
            video.last_frame_no = Some(frame_no);
        }
        video.first_at.get_or_insert(now);
        video.last_at = Some(now);
    }

    /// `count` pictures of a stream were decoded, the newest `width` x `height` pixels.
    pub(crate) fn pictures(&mut self, key: u64, track: u32, height: u16, count: u64, width: u32, rows: u32) {
        let now = Instant::now();
        let video = self.peer(key).video.entry((track, height)).or_default();
        video.pictures += count;
        video.first_picture_at.get_or_insert(now);
        video.last_picture_at = Some(now);
        video.size = (width, rows);
    }

    /// The peer left the call: what was seen of it goes.
    pub(crate) fn forget(&mut self, key: Option<u64>) {
        match key {
            Some(key) => {
                self.peers.remove(&key);
            }
            None => self.peers.clear(),
        }
    }
}

/// Milliseconds from `base` to `at`; `null` when it has not happened.
fn since(base: Instant, at: Option<Instant>) -> serde_json::Value {
    at.map_or(serde_json::Value::Null, |at| {
        serde_json::json!(at.saturating_duration_since(base).as_millis() as u64)
    })
}

/// The report of this participant: its own state, and one entry per connected peer.
pub(crate) fn report(s: &MeetState) -> serde_json::Value {
    let base = s
        .room
        .as_ref()
        .and_then(|room| room.entered_at)
        .unwrap_or(s.clock);
    let now = Instant::now();
    let wall = wall_ms();
    let playout = s.playout.as_ref().map(|shared| lock(shared));
    let mut peers = Vec::new();
    for r in &s.remotes {
        let proof = s.proof.peers.get(&r.key);
        let link = s.endpoint.as_ref().map(|e| e.peer_stats(r.handle));
        let audio = playout
            .as_ref()
            .and_then(|p| {
                let jitter = p.peers.get(&r.key)?;
                let probe = p.probes.get(&r.key)?;
                let stats = jitter.stats();
                Some(serde_json::json!({
                    "received": stats.received,
                    "played": stats.played,
                    "silent": stats.silent,
                    "late": stats.late,
                    "overflow": stats.overflow,
                    "buffered": jitter.buffered(),
                    "samples": probe.samples,
                    "active_packets": probe.active_packets,
                    "tone_hz": probe.tone_hz(),
                    "level_db": probe.level_db(),
                    "onsets_wall_ms": probe.onsets(),
                    "first_sound_wall_ms": probe.sound_span_ms().map(|(first, _)| first),
                    "last_sound_wall_ms": probe.sound_span_ms().map(|(_, last)| last),
                }))
            })
            .unwrap_or(serde_json::Value::Null);
        let mut video = Vec::new();
        for ((track, rendition), input) in &r.received {
            let stats = input.rules.stats();
            let seen = proof.and_then(|p| p.video.get(&(*track, *rendition)));
            video.push(serde_json::json!({
                "track": track_slot(*track).map_or("other", |slot| SOURCES[slot]),
                "rendition": rendition,
                "codec": input.rules.codec().or(input.seen).map(|c| c.label()),
                "shown": input.shown,
                "via_other": input.via != r.handle,
                "packets": stats.packets,
                "keyframes": stats.keyframes,
                "gaps": stats.gaps,
                "late": stats.late,
                "dropped": stats.dropped,
                "keyframe_requests": stats.requests,
                "decoded": stats.decoded,
                "wire_packets": seen.map(|v| v.packets),
                "pictures": seen.map(|v| v.pictures),
                "frames": seen.map(|v| v.frames),
                "last_frame_no": seen.and_then(|v| v.last_frame_no),
                "bytes": seen.map(|v| v.bytes),
                "width": seen.map(|v| v.size.0),
                "rows": seen.map(|v| v.size.1),
                "first_packet_ms": since(base, seen.and_then(|v| v.first_at)),
                "last_packet_ms": since(base, seen.and_then(|v| v.last_at)),
                "first_picture_ms": since(base, seen.and_then(|v| v.first_picture_at)),
                "last_picture_ms": since(base, seen.and_then(|v| v.last_picture_at)),
            }));
        }
        peers.push(serde_json::json!({
            "name": remote_name(s, &r.node_id),
            "node": short_id(&r.node_id),
            "connected_ms": since(base, proof.and_then(|p| p.connected_at)),
            "direct": link.as_ref().map(|l| l.direct),
            "rtt_ms": link.as_ref().map(|l| l.rtt_us as f64 / 1000.0),
            "bytes_sent": link.as_ref().map(|l| l.bytes_sent),
            "bytes_received": link.as_ref().map(|l| l.bytes_received),
            "lost_packets": link.as_ref().map(|l| l.lost_packets),
            "frames_sent": link.as_ref().map(|l| l.frames_sent),
            "frames_received": link.as_ref().map(|l| l.frames_received),
            "muted": r.state.map(|st| st.muted),
            "deafened": r.state.map(|st| st.deafened),
            "hand": r.state.map(|st| st.hand),
            "sends_audio": r.sync.as_ref().map(|y| y.sends_audio),
            "sends_camera": r.sync.as_ref().map(|y| y.sends_camera),
            "audio_frames": proof.map(|p| p.audio_frames),
            "first_audio_ms": since(base, proof.and_then(|p| p.first_audio_at)),
            "last_audio_ms": since(base, proof.and_then(|p| p.last_audio_at)),
            "audio": audio,
            "video": video,
        }));
    }
    let sending: Vec<serde_json::Value> = s
        .video_out
        .iter()
        .map(|((track, rendition), out)| {
            serde_json::json!({
                "track": track_slot(*track).map_or("other", |slot| SOURCES[slot]),
                "rendition": rendition,
                "h264_packets": out.h264_packets,
                "jpeg_frames": out.jpeg_frames,
                "dropped": out.dropped,
            })
        })
        .collect();
    serde_json::json!({
        "name": s.name,
        "now_ms": now.saturating_duration_since(base).as_millis() as u64,
        "wall_ms": wall,
        "pumps": s.pace.pumps(),
        "in_call": s.room.as_ref().is_some_and(|room| matches!(room.stage, Stage::InRoom)),
        "room": s.room.as_ref().map(|room| room.room_id.clone()),
        "mic_on": s.mic_on,
        "cam_on": s.cam_on,
        "deafened": s.deafened,
        "codec": codec_status(s),
        "peers": peers,
        "sending": sending,
    })
}

#[cfg(test)]
#[path = "call_proof_test.rs"]
mod call_proof_test;
