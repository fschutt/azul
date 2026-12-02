//! Forwarder selection and tile culling for rooms that route media over peers instead of a server.
//!
//! Pure functions of what the peers report, so every peer that runs them on the same input
//! reaches the same plan.

use core::ffi::c_void;

use azul_css::OptionU64;

const SHARED_FORWARDING_ROOM: u32 = 8;
const UPLINK_HEADROOM: f64 = 0.85;
const FANOUT_COVER: f64 = 1.5;
const BATTERY_PENALTY: f32 = 0.3;
/// Rendition heights and the bitrates (kbit/s) the planner assumes for them. 540
/// (960x540) covers the common 200-logical-px tile on a 2x display without
/// jumping to 720.
const LADDER: [(u32, u32); 5] = [(90, 120), (180, 250), (360, 600), (540, 1000), (720, 1500)];

/// What a peer can contribute to forwarding, as measured or reported by that peer.
#[repr(C)]
#[derive(Debug, Copy, Clone, PartialEq)]
pub struct IrohPeerCapacity {
    /// Connection handle or roster index identifying the peer.
    pub peer: u64,
    /// Estimated upload capacity in kbit/s.
    pub uplink_kbps: u32,
    /// Ratio of recent intervals without packet loss spikes or RTT jumps (`0.0` to `1.0`).
    pub stability: f32,
    /// Whether this peer currently reports running on battery power.
    pub on_battery: bool,
    /// Reachable only through a relay, as browsers are.
    pub relay_only: bool,
    /// The user declined to forward other people's media.
    pub opted_out: bool,
}

impl IrohPeerCapacity {
    /// A stable, mains-powered, directly reachable peer with `uplink_kbps` of upload.
    ///
    /// # Arguments
    ///
    /// * `peer` - Peer value as `u64` (for example `0` or `1`).
    /// * `uplink_kbps` - Uplink kbps value as `u32` (for example `0` or `1`).
    ///
    /// # Returns
    ///
    /// A newly constructed `IrohPeerCapacity` instance ready for configuration or use.
    pub fn create(peer: u64, uplink_kbps: u32) -> Self {
        IrohPeerCapacity {
            peer,
            uplink_kbps,
            stability: 1.0,
            on_battery: false,
            relay_only: false,
            opted_out: false,
        }
    }

    /// Forwarding score: uplink times stability, cut to 30 percent on battery, 0 when relay-only or opted out.
    ///
    /// # Returns
    ///
    /// Computed `f32` result (for example `1.0`).
    pub fn score(&self) -> f32 {
        if self.relay_only || self.opted_out {
            return 0.0;
        }
        let battery = if self.on_battery {
            BATTERY_PENALTY
        } else {
            1.0
        };
        self.uplink_kbps as f32 * self.stability.clamp(0.0, 1.0) * battery
    }
}

/// How a video tile is shown, which caps the resolution it requests.
#[repr(C)]
#[derive(Debug, Copy, Clone, PartialEq, Eq, Hash)]
pub enum IrohTileRole {
    /// The presentation or main speaker.
    Stage,
    /// Active speakers next to the stage.
    Side,
    /// Recent speakers in the strip.
    Filmstrip,
    /// A tile of the paged gallery.
    Gallery,
    /// A tile the viewer pinned.
    Pinned,
}

impl IrohTileRole {
    /// Largest rendition height this role may request in a room of `room_size` people.
    ///
    /// # Arguments
    ///
    /// * `room_size` - Room size value as `u32` (for example `0` or `1`).
    ///
    /// # Returns
    ///
    /// Computed `u32` result (for example `0` or `1`).
    pub fn max_height(&self, room_size: u32) -> u32 {
        use IrohTileRole::*;
        match (room_size, self) {
            (0..=8, Filmstrip) => 360,
            (0..=8, _) => 720,
            (9..=25, Stage | Pinned) => 720,
            (9..=25, Side | Gallery) => 360,
            (9..=25, Filmstrip) => 180,
            (26..=64, Stage | Pinned) => 720,
            (26..=64, Side) => 360,
            (26..=64, Filmstrip | Gallery) => 180,
            (_, Stage) => 720,
            (_, Pinned) => 360,
            (_, Side) => 180,
            (_, Filmstrip | Gallery) => 90,
        }
    }

    /// Rendition height (90, 180, 360 or 720) to request for a tile `tile_height` logical pixels tall; 0 for a hidden tile.
    ///
    /// # Arguments
    ///
    /// * `tile_height` - Tile height value as `f32` (for example `1.0`).
    /// * `scale_factor` - Scale factor value as `f32` (for example `1.0`).
    /// * `room_size` - Room size value as `u32` (for example `0` or `1`).
    ///
    /// # Returns
    ///
    /// Computed `u32` result (for example `0` or `1`).
    pub fn rendition_height(&self, tile_height: f32, scale_factor: f32, room_size: u32) -> u32 {
        let needed = tile_height * scale_factor.max(1.0);
        if needed.is_nan() || needed <= 0.0 {
            return 0;
        }
        let capped = needed.min(self.max_height(room_size) as f32);
        LADDER
            .iter()
            .map(|(height, _)| *height)
            .find(|height| capped <= *height as f32)
            .unwrap_or(LADDER[LADDER.len() - 1].0)
    }
}

/// Chooses which peers of a room forward media for everyone else.
#[repr(C)]
#[derive(Debug)]
pub struct IrohLoadBalancer {
    /// Opaque pointer to the underlying `IrohLoadBalancer` state.
    pub ptr: *mut c_void,
    /// Whether dropping this handle destroys the owned allocation (managed internally across copies and FFI calls).
    pub run_destructor: bool,
}

#[derive(Debug, Clone)]
struct Room {
    peers: Vec<IrohPeerCapacity>,
    backbone: Vec<u64>,
    /// Rooms of up to this many people let every peer forward.
    mesh_cap: u32,
}

impl Default for Room {
    fn default() -> Self {
        Room {
            peers: Vec::new(),
            backbone: Vec::new(),
            mesh_cap: SHARED_FORWARDING_ROOM,
        }
    }
}

impl Clone for IrohLoadBalancer {
    fn clone(&self) -> Self {
        Self::from_room(self.room().cloned().unwrap_or_default())
    }
}

impl Default for IrohLoadBalancer {
    fn default() -> Self {
        Self::create()
    }
}

impl Drop for IrohLoadBalancer {
    fn drop(&mut self) {
        if self.run_destructor && !self.ptr.is_null() {
            drop(unsafe { Box::from_raw(self.ptr.cast::<Room>()) });
        }
        self.ptr = core::ptr::null_mut();
        self.run_destructor = false;
    }
}

impl IrohLoadBalancer {
    fn from_room(room: Room) -> Self {
        IrohLoadBalancer {
            ptr: Box::into_raw(Box::new(room)).cast::<c_void>(),
            run_destructor: true,
        }
    }

    fn room(&self) -> Option<&Room> {
        unsafe { self.ptr.cast::<Room>().as_ref() }
    }

    fn room_mut(&mut self) -> Option<&mut Room> {
        unsafe { self.ptr.cast::<Room>().as_mut() }
    }

    /// An empty room.
    ///
    /// # Returns
    ///
    /// A newly constructed `IrohLoadBalancer` instance ready for configuration or use.
    pub fn create() -> Self {
        Self::from_room(Room::default())
    }

    /// Adds `capacity`, replacing the earlier record of the same peer.
    ///
    /// # Arguments
    ///
    /// * `capacity` - Capacity parameter (`IrohPeerCapacity`, passed as `IrohPeerCapacity`).
    pub fn set_peer(&mut self, capacity: IrohPeerCapacity) {
        let Some(room) = self.room_mut() else { return };
        match room.peers.iter_mut().find(|p| p.peer == capacity.peer) {
            Some(existing) => *existing = capacity,
            None => room.peers.push(capacity),
        }
    }

    /// Removes a peer and drops it from the backbone. Returns whether it was present.
    ///
    /// # Arguments
    ///
    /// * `peer` - Peer value as `u64` (for example `0` or `1`).
    ///
    /// # Returns
    ///
    /// `true` if `remove_peer` succeeded or matched, or `false` otherwise.
    pub fn remove_peer(&mut self, peer: u64) -> bool {
        let Some(room) = self.room_mut() else {
            return false;
        };
        room.backbone.retain(|p| *p != peer);
        let before = room.peers.len();
        room.peers.retain(|p| p.peer != peer);
        room.peers.len() != before
    }

    /// Number of peers in the room.
    ///
    /// # Returns
    ///
    /// Computed `usize` result (for example `0` or `1`).
    pub fn peer_count(&self) -> usize {
        self.room().map_or(0, |room| room.peers.len())
    }

    /// Chooses forwarders able to carry `fanout_kbps` of culled demand. Returns how many were chosen.
    ///
    /// # Arguments
    ///
    /// * `fanout_kbps` - Fanout kbps value as `u64` (for example `0` or `1`).
    ///
    /// # Returns
    ///
    /// Computed `usize` result (for example `0` or `1`).
    pub fn select_backbone(&mut self, fanout_kbps: u64) -> usize {
        let Some(room) = self.room_mut() else {
            return 0;
        };
        room.backbone = backbone(&room.peers, fanout_kbps, room.mesh_cap);
        room.backbone.len()
    }

    /// The forwarder at `index`, best score first, after `select_backbone`.
    ///
    /// # Arguments
    ///
    /// * `index` - Zero-based item index (for example `0` for the first item).
    ///
    /// # Returns
    ///
    /// `OptionU64::Some(U64)` when available, or `OptionU64::None` if absent.
    pub fn backbone_peer(&self, index: usize) -> OptionU64 {
        self.room()
            .and_then(|room| room.backbone.get(index).copied())
            .into()
    }

    /// Whether `peer` was chosen as a forwarder by the last `select_backbone`.
    ///
    /// # Arguments
    ///
    /// * `peer` - Peer value as `u64` (for example `0` or `1`).
    ///
    /// # Returns
    ///
    /// `true` if the condition holds, or `false` otherwise.
    pub fn is_backbone(&self, peer: u64) -> bool {
        self.room()
            .is_some_and(|room| room.backbone.contains(&peer))
    }

    /// Sets the full-mesh threshold to `room_size` peers (default 8); larger rooms select `max(ceil(sqrt(N)), ceil(N / 8))` forwarders ordered by capacity.
    ///
    /// # Arguments
    ///
    /// * `room_size` - Room size value as `u32` (for example `0` or `1`).
    pub fn set_mesh_cap(&mut self, room_size: u32) {
        if let Some(room) = self.room_mut() {
            room.mesh_cap = room_size;
        }
    }

    /// Minimum forwarder count for a room of `room_size`: everyone up to 8 people, then max(ceil(sqrt N), ceil(N / 8)).
    ///
    /// # Arguments
    ///
    /// * `room_size` - Room size value as `u32` (for example `0` or `1`).
    ///
    /// # Returns
    ///
    /// Computed `u32` result (for example `0` or `1`).
    pub fn backbone_size(room_size: u32) -> u32 {
        forwarder_count(room_size, SHARED_FORWARDING_ROOM)
    }

    /// Bitrate in kbit/s the planner assumes for a rendition of `height` pixels.
    ///
    /// # Arguments
    ///
    /// * `height` - Height in physical pixels (for example `600`).
    ///
    /// # Returns
    ///
    /// Computed `u32` result (for example `0` or `1`).
    pub fn rendition_kbps(height: u32) -> u32 {
        LADDER
            .iter()
            .find(|(h, _)| height <= *h)
            .map_or(LADDER[LADDER.len() - 1].1, |(_, kbps)| *kbps)
    }
}

/// Everyone in a room of up to `mesh_cap` people, else max(ceil(sqrt N), ceil(N / 8)).
fn forwarder_count(room_size: u32, mesh_cap: u32) -> u32 {
    if room_size <= mesh_cap {
        return room_size;
    }
    let sqrt = (room_size as f64).sqrt().ceil() as u32;
    sqrt.max(room_size.div_ceil(8))
}

fn backbone(peers: &[IrohPeerCapacity], fanout_kbps: u64, mesh_cap: u32) -> Vec<u64> {
    let mut ranked: Vec<&IrohPeerCapacity> = peers.iter().filter(|p| p.score() > 0.0).collect();
    ranked.sort_by(|a, b| {
        b.score()
            .total_cmp(&a.score())
            .then_with(|| a.peer.cmp(&b.peer))
    });
    let room_size = u32::try_from(peers.len()).unwrap_or(u32::MAX);
    let mut chosen = (forwarder_count(room_size, mesh_cap) as usize).min(ranked.len());
    let usable = |count: usize| {
        ranked[..count]
            .iter()
            .map(|p| p.uplink_kbps as f64 * UPLINK_HEADROOM)
            .sum::<f64>()
    };
    while chosen < ranked.len() && usable(chosen) < FANOUT_COVER * fanout_kbps as f64 {
        chosen += 1;
    }
    ranked[..chosen].iter().map(|p| p.peer).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn room(uplinks: &[u32]) -> IrohLoadBalancer {
        let mut lb = IrohLoadBalancer::create();
        for (i, up) in uplinks.iter().enumerate() {
            lb.set_peer(IrohPeerCapacity::create(i as u64 + 1, *up));
        }
        lb
    }

    #[test]
    fn small_rooms_share_forwarding() {
        assert_eq!(IrohLoadBalancer::backbone_size(1), 1);
        assert_eq!(IrohLoadBalancer::backbone_size(8), 8);
        assert_eq!(IrohLoadBalancer::backbone_size(9), 3);
        assert_eq!(IrohLoadBalancer::backbone_size(64), 8);
        assert_eq!(IrohLoadBalancer::backbone_size(256), 32);
    }

    #[test]
    fn backbone_prefers_strong_uplinks_and_grows_with_demand() {
        let uplinks: Vec<u32> = (1..=16).map(|i| i * 1000).collect();
        let mut lb = room(&uplinks);
        assert_eq!(lb.select_backbone(0), 4);
        assert_eq!(lb.backbone_peer(0), OptionU64::Some(16));
        assert!(lb.is_backbone(13) && !lb.is_backbone(12));
        let grown = lb.select_backbone(60_000);
        assert!(grown > 4);
        let usable: f64 = (0..grown)
            .map(|i| match lb.backbone_peer(i) {
                OptionU64::Some(p) => p as f64 * 1000.0 * UPLINK_HEADROOM,
                OptionU64::None => 0.0,
            })
            .sum();
        assert!(usable >= FANOUT_COVER * 60_000.0);
    }

    #[test]
    fn relay_only_battery_and_opted_out_peers_rank_last_or_never() {
        let mut lb = room(&[5000, 5000, 5000]);
        let mut phone = IrohPeerCapacity::create(2, 9000);
        phone.on_battery = true;
        lb.set_peer(phone);
        let mut browser = IrohPeerCapacity::create(3, 50_000);
        browser.relay_only = true;
        lb.set_peer(browser);
        assert_eq!(lb.select_backbone(0), 2);
        assert_eq!(lb.backbone_peer(0), OptionU64::Some(1));
        assert_eq!(lb.backbone_peer(1), OptionU64::Some(2));
        assert!(!lb.is_backbone(3));
    }

    #[test]
    fn a_room_above_its_mesh_cap_picks_the_strongest_forwarders() {
        let mut lb = room(&[1000, 50_000, 30_000]);
        assert_eq!(
            lb.select_backbone(0),
            3,
            "three people fit the default mesh cap of 8"
        );
        lb.set_mesh_cap(2);
        assert_eq!(
            lb.select_backbone(0),
            2,
            "max(ceil(sqrt 3), ceil(3 / 8)) = 2"
        );
        assert_eq!(lb.backbone_peer(0), OptionU64::Some(2));
        assert_eq!(lb.backbone_peer(1), OptionU64::Some(3));
        assert_eq!(lb.backbone_peer(2), OptionU64::None);
        assert!(!lb.is_backbone(1));
        lb.set_mesh_cap(3);
        assert_eq!(
            lb.select_backbone(0),
            3,
            "a room at its mesh cap lets everyone forward"
        );
    }

    #[test]
    fn a_room_above_its_mesh_cap_still_grows_the_backbone_with_demand() {
        let mut lb = room(&[1000, 50_000, 30_000]);
        lb.set_mesh_cap(2);
        // 1.5 x 60 000 kbit/s is more than 0.85 x (50 000 + 30 000): the third peer is needed.
        assert_eq!(lb.select_backbone(60_000), 3);
    }

    #[test]
    fn the_same_reports_in_any_order_give_the_same_backbone() {
        let reports = [
            (7_u64, 4000_u32),
            (3, 9000),
            (11, 9000),
            (5, 1500),
            (2, 4000),
        ];
        let mut forward = IrohLoadBalancer::create();
        let mut backward = IrohLoadBalancer::create();
        for (peer, up) in reports {
            forward.set_peer(IrohPeerCapacity::create(peer, up));
        }
        for (peer, up) in reports.iter().rev() {
            backward.set_peer(IrohPeerCapacity::create(*peer, *up));
        }
        forward.set_mesh_cap(2);
        backward.set_mesh_cap(2);
        let n = forward.select_backbone(0);
        assert_eq!(n, 3);
        assert_eq!(backward.select_backbone(0), n);
        for i in 0..n {
            assert_eq!(forward.backbone_peer(i), backward.backbone_peer(i));
        }
        // Equal scores rank by peer: 3 before 11, then 2 before 7.
        assert_eq!(forward.backbone_peer(0), OptionU64::Some(3));
        assert_eq!(forward.backbone_peer(1), OptionU64::Some(11));
        assert_eq!(forward.backbone_peer(2), OptionU64::Some(2));
    }

    #[test]
    fn a_cloned_balancer_keeps_its_mesh_cap() {
        let mut lb = room(&[1000, 50_000, 30_000]);
        lb.set_mesh_cap(2);
        let mut copy = lb.clone();
        assert_eq!(copy.select_backbone(0), 2);
    }

    #[test]
    fn tiles_request_the_smallest_sufficient_rendition() {
        assert_eq!(IrohTileRole::Gallery.rendition_height(100.0, 1.0, 4), 180);
        assert_eq!(IrohTileRole::Gallery.rendition_height(400.0, 2.0, 4), 720);
        assert_eq!(IrohTileRole::Gallery.rendition_height(400.0, 2.0, 100), 90);
        assert_eq!(IrohTileRole::Pinned.rendition_height(1080.0, 1.0, 100), 360);
        assert_eq!(IrohTileRole::Stage.rendition_height(0.0, 1.0, 4), 0);
        assert_eq!(IrohLoadBalancer::rendition_kbps(180), 250);
    }

    #[test]
    fn a_tile_of_400_device_pixels_asks_for_540_not_720() {
        // The common gallery tile: 200 logical px tall on a 2x display. 720
        // rows are 1.8x what it shows (and 1.8x the pixels in every capture,
        // encode, decode and upload pass); the 960x540 rung covers it.
        assert_eq!(IrohTileRole::Gallery.rendition_height(200.0, 2.0, 4), 540);
        assert_eq!(IrohTileRole::Gallery.rendition_height(280.0, 2.0, 4), 720);
        assert_eq!(IrohLoadBalancer::rendition_kbps(540), 1000);
    }
}
