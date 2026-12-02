//! Pure per-pass synchronization schedule for GPU frame submission.
//!
//! [`FrameSchedule`] tracks at most one in-flight display-list scene build and pending
//! scene-builder queue traffic so the UI thread avoids blocking on `flush_scene_builder` during
//! normal scene rebuilds while preserving strict transaction ordering:
//! 1. Idle non-display-list transactions send, flush, and render synchronously.
//! 2. Unforced display-list transactions send through the scene builder without waiting, waking
//!    when [`FrameSchedule::on_published`] observes the rendered epoch.
//! 3. Transactions sent while a scene is in flight route through the scene builder without
//!    flushing so image updates, bindings, and scroll offsets never overtake the scene.
//! 4. A second display list while one is in flight flushes both (bounds epoch lag to 1).
//! 5. Forced passes (first frame, resize, `AZ_WR_SYNC_SCENE=1`) always flush.
//! 6. Async sends mark the queue `queued` until the next flush.
//! 7. [`FrameSchedule::VALVE`] forces a flush on the next pass if an in-flight scene stalls.

use std::time::{Duration, Instant};

use webrender::api::{Epoch, PipelineId};

/// What a pass is about to hand the renderer.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct FrameShape {
    /// True when the pass only presents an already-published frame without sending a transaction.
    pub empty: bool,
    /// The transaction carries a display list - the first one's pipeline and
    /// epoch (`Transaction::first_display_list`) - so the scene is built again.
    pub scene: Option<(PipelineId, Epoch)>,
}

impl FrameShape {
    /// Derives the [`FrameShape`] for `txn`, or an empty shape when `only_shows_a_published_frame` is true.
    #[must_use]
    pub fn of(txn: &webrender::Transaction, only_shows_a_published_frame: bool) -> Self {
        Self {
            empty: only_shows_a_published_frame,
            scene: if only_shows_a_published_frame {
                None
            } else {
                txn.first_display_list()
            },
        }
    }
}

/// What the shell knows about the pass that asks.
#[derive(Debug, Clone, Copy)]
pub struct FramePass {
    /// The pass must show what it sends (rule 5).
    pub forced_sync: bool,
    /// The renderer published a frame the shell has not drawn yet.
    pub frame_waiting: bool,
    /// The time of the pass.
    pub now: Instant,
}

/// What the shell does with the pass's transaction.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct FrameSend {
    /// Whether to submit a transaction (`false` on present-only passes).
    pub send: bool,
    /// Before the send: `Transaction::use_scene_builder_thread`, whatever the
    /// builder decided ([`Self::route`]).
    pub through_scene_builder: bool,
    /// After the send: wait until both of the renderer's threads are done
    /// with everything sent so far.
    pub flush: bool,
    /// Take in what the renderer published, draw and present. `false`: the
    /// pass ends after the send and the window keeps the frame it shows.
    pub render: bool,
    /// A scene went out without a wait: have a pass come once
    /// [`FrameSchedule::VALVE`] has gone by, in case no wake does
    /// ([`FrameSchedule::valve_due`]).
    pub arm_valve: bool,
}

impl FrameSend {
    /// Put `txn` on the queue this decision names. A transaction with a
    /// display list or a resource update takes the scene builder's queue by
    /// itself; this is for the one the builder let skip it.
    pub fn route(&self, txn: &mut webrender::Transaction) {
        if self.through_scene_builder {
            txn.use_scene_builder_thread();
        }
    }
}

/// A scene sent without a wait and not seen in a frame yet.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct SceneInFlight {
    pipeline: PipelineId,
    epoch: Epoch,
    sent_at: Instant,
}

/// The state behind [`FrameSend`]. See the module docs.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct FrameSchedule {
    /// The scene that was sent without a wait and that no frame the renderer
    /// took in shows yet. At most one (rule 4).
    in_flight: Option<SceneInFlight>,
    /// Something was sent without a wait since the last wait: the scene
    /// builder's queue is not known to be empty (rule 6).
    queued: bool,
}

impl FrameSchedule {
    /// How long a scene may be in flight before a pass waits for it (rule 7).
    pub const VALVE: Duration = Duration::from_secs(2);

    /// Creates a settled schedule with no in-flight scene or queued transactions.
    #[must_use]
    pub const fn new() -> Self {
        Self {
            in_flight: None,
            queued: false,
        }
    }

    /// The scene in flight: the pipeline and the epoch the renderer reports
    /// once a frame shows it.
    #[must_use]
    pub fn scene_in_flight(&self) -> Option<(PipelineId, Epoch)> {
        self.in_flight.map(|scene| (scene.pipeline, scene.epoch))
    }

    /// Whether anything sent without a wait may still be on its way.
    #[must_use]
    pub const fn unsettled(&self) -> bool {
        self.in_flight.is_some() || self.queued
    }

    /// Returns `true` if the in-flight scene has exceeded [`Self::VALVE`], requiring the next
    /// pass to flush (always `false` when idle).
    #[must_use]
    pub fn valve_due(&self, now: Instant) -> bool {
        self.in_flight
            .is_some_and(|scene| now.saturating_duration_since(scene.sent_at) >= Self::VALVE)
    }

    /// Resets the schedule after the shell submitted and flushed a transaction outside a normal
    /// pass (such transactions must route through the scene builder). Omitting this call is safe
    /// and only causes conservative extra synchronization until the next flush.
    pub fn waited_outside_a_pass(&mut self) {
        *self = Self::new();
    }

    /// Computes the send/flush/render decision for `shape` and `pass`, updating in-flight state.
    pub fn on_send(&mut self, shape: FrameShape, pass: FramePass) -> FrameSend {
        let unsettled = self.unsettled();
        let valve = self.valve_due(pass.now);

        if shape.empty {
            // Present-only pass: flush pending work only if forced_sync or the valve elapsed.
            let flush = unsettled && (pass.forced_sync || valve);
            if flush {
                *self = Self::new();
            }
            return FrameSend {
                send: false,
                through_scene_builder: false,
                flush,
                render: flush || pass.frame_waiting,
                arm_valve: false,
            };
        }

        let flush = match (self.in_flight.is_some(), shape.scene.is_some()) {
            // Rule 1: a transaction without a display list, no scene in
            // flight. (With something still queued it takes the queue, rule 6.)
            (false, false) => true,
            // Rule 2 - unless the pass must be in step.
            (false, true) => pass.forced_sync,
            // Rule 3 - unless the pass must be in step or the valve opened.
            (true, false) => pass.forced_sync || valve,
            // Rule 4: never two scenes in flight.
            (true, true) => true,
        };
        // Whatever is sent while something is on its way goes behind it; a
        // display list goes through the scene builder in any case.
        let through_scene_builder = unsettled || shape.scene.is_some();

        let mut arm_valve = false;
        if flush {
            // The wait covers everything sent before it.
            *self = Self::new();
        } else {
            self.queued = true;
            if let Some((pipeline, epoch)) = shape.scene {
                self.in_flight = Some(SceneInFlight {
                    pipeline,
                    epoch,
                    sent_at: pass.now,
                });
                arm_valve = true;
            }
        }

        FrameSend {
            send: true,
            through_scene_builder,
            flush,
            render: flush || pass.frame_waiting,
            arm_valve,
        }
    }

    /// Updates in-flight state from `Renderer::update` pipeline epochs. Returns `true` when the
    /// in-flight scene lands so the caller can invalidate submitted digests
    /// (`GpuStateManager::invalidate_submitted_digests`); keeps `queued` set for trailing traffic.
    pub fn on_published(&mut self, epoch_of: impl Fn(PipelineId) -> Option<Epoch>) -> bool {
        let Some(scene) = self.in_flight else {
            return false;
        };
        let landed = epoch_of(scene.pipeline).is_some_and(|epoch| epoch.0 >= scene.epoch.0);
        if landed {
            self.in_flight = None;
        }
        landed
    }
}

/// Two-wire test model of the renderer (slow scene-builder queue vs. immediate backend) for
/// verifying transaction ordering.
#[cfg(test)]
pub(crate) struct Wires<T> {
    /// In the scene builder's queue, in the order sent: number, whether it
    /// carries a display list, payload.
    queue: Vec<(usize, bool, T)>,
    /// What the render backend applied, in its order.
    pub(crate) applied: Vec<(usize, T)>,
    sent: usize,
}

#[cfg(test)]
impl<T> Wires<T> {
    pub(crate) const fn new() -> Self {
        Self {
            queue: Vec::new(),
            applied: Vec::new(),
            sent: 0,
        }
    }

    /// A shell sends a transaction; returns its number.
    pub(crate) fn send(&mut self, takes_scene_builder_queue: bool, scene: bool, payload: T) -> usize {
        let n = self.sent;
        self.sent += 1;
        if takes_scene_builder_queue {
            self.queue.push((n, scene, payload));
        } else {
            assert!(!scene, "a display list always takes the scene builder's queue");
            self.applied.push((n, payload));
        }
        n
    }

    /// The scene builder gets through its queue (what a flush waits for).
    pub(crate) fn drain(&mut self) {
        for (n, _, payload) in self.queue.drain(..) {
            self.applied.push((n, payload));
        }
    }

    /// The scene builder gets through its queue up to and including the first
    /// display list in it; what was sent behind that one stays queued.
    pub(crate) fn drain_through_the_scene(&mut self) {
        let Some(at) = self.queue.iter().position(|(_, scene, _)| *scene) else {
            return;
        };
        for (n, _, payload) in self.queue.drain(..=at) {
            self.applied.push((n, payload));
        }
    }

    /// The display lists waiting in the scene builder's queue.
    pub(crate) fn scenes_queued(&self) -> usize {
        self.queue.iter().filter(|(_, scene, _)| *scene).count()
    }

    /// Whether anything waits in the scene builder's queue.
    pub(crate) fn anything_queued(&self) -> bool {
        !self.queue.is_empty()
    }

    /// Whether the render backend applied the transactions in the order they
    /// were sent.
    pub(crate) fn in_order(&self) -> bool {
        self.applied.windows(2).all(|pair| pair[0].0 < pair[1].0)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const VIEW: PipelineId = PipelineId(1, 7);

    fn scene(epoch: u32) -> FrameShape {
        FrameShape {
            empty: false,
            scene: Some((VIEW, Epoch(epoch))),
        }
    }

    /// A transaction without a display list: values, offsets, image updates.
    const VALUES: FrameShape = FrameShape {
        empty: false,
        scene: None,
    };

    /// Present-only pass (no transaction to send).
    const NOTHING: FrameShape = FrameShape {
        empty: true,
        scene: None,
    };

    fn pass(now: Instant) -> FramePass {
        FramePass {
            forced_sync: false,
            frame_waiting: false,
            now,
        }
    }

    fn forced(now: Instant) -> FramePass {
        FramePass {
            forced_sync: true,
            ..pass(now)
        }
    }

    fn woken(now: Instant) -> FramePass {
        FramePass {
            frame_waiting: true,
            ..pass(now)
        }
    }

    /// (send, through the scene builder, flush, render, arm the valve)
    fn said(send: FrameSend) -> (bool, bool, bool, bool, bool) {
        (
            send.send,
            send.through_scene_builder,
            send.flush,
            send.render,
            send.arm_valve,
        )
    }

    /// Rule 1. The frames of a gesture are what they were: sent the way the
    /// builder routed them, waited for, drawn in their pass.
    /// Mutation: `(false, false) => false` in `on_send` fails the first line.
    #[test]
    fn a_transaction_without_a_list_is_sent_waited_for_and_drawn_as_before() {
        let t = Instant::now();
        let mut schedule = FrameSchedule::new();
        for _ in 0..3 {
            assert_eq!(
                said(schedule.on_send(VALUES, pass(t))),
                (true, false, true, true, false)
            );
            assert_eq!(schedule, FrameSchedule::new(), "nothing is in flight after a wait");
        }
    }

    /// Rule 2: a display list goes out without flushing and arms the valve.
    /// Mutation: `(false, true) => true` waits and fails.
    #[test]
    fn a_display_list_is_sent_without_the_wait_and_drawn_when_it_is_published() {
        let t = Instant::now();
        let mut schedule = FrameSchedule::new();
        assert_eq!(
            said(schedule.on_send(scene(5), pass(t))),
            (true, true, false, false, true)
        );
        assert_eq!(schedule.scene_in_flight(), Some((VIEW, Epoch(5))));

        // Woken pass with no transaction draws without flushing.
        assert_eq!(
            said(schedule.on_send(NOTHING, woken(t))),
            (false, false, false, true, false)
        );
        // The renderer still reports the list before: in flight.
        assert!(!schedule.on_published(|_| Some(Epoch(4))));
        assert!(!schedule.on_published(|_| None));
        assert_eq!(schedule.scene_in_flight(), Some((VIEW, Epoch(5))));
        // Now it reports the scene's epoch (or a later one).
        assert!(schedule.on_published(|pipeline| (pipeline == VIEW).then_some(Epoch(5))));
        assert_eq!(schedule.scene_in_flight(), None);
        assert!(!schedule.on_published(|_| Some(Epoch(9))), "reported once");
    }

    /// Rule 3: transactions sent while a scene is in flight route through the scene builder
    /// without flushing, drawing only when a published frame is waiting.
    /// Mutation: `through_scene_builder = shape.scene.is_some()` overtakes the scene.
    #[test]
    fn while_a_scene_is_in_flight_everything_queues_behind_it() {
        let t = Instant::now();
        let mut schedule = FrameSchedule::new();
        let _ = schedule.on_send(scene(5), pass(t));
        assert_eq!(
            said(schedule.on_send(VALUES, pass(t))),
            (true, true, false, false, false)
        );
        assert_eq!(
            said(schedule.on_send(VALUES, woken(t))),
            (true, true, false, true, false)
        );
        assert_eq!(schedule.scene_in_flight(), Some((VIEW, Epoch(5))), "still the one scene");
    }

    /// Rule 4. A second display list while one is in flight is waited for:
    /// never two scenes in flight.
    /// Mutation: `(true, true) => false` leaves two.
    #[test]
    fn a_second_display_list_waits_for_both() {
        let t = Instant::now();
        let mut schedule = FrameSchedule::new();
        let _ = schedule.on_send(scene(5), pass(t));
        assert_eq!(
            said(schedule.on_send(scene(6), pass(t))),
            (true, true, true, true, false)
        );
        assert_eq!(schedule, FrameSchedule::new());
    }

    /// Rule 5: `forced_sync` passes flush regardless of payload or in-flight state.
    /// Mutation: dropping `pass.forced_sync` from `(false, true)` omits the flush.
    #[test]
    fn a_forced_pass_waits_whatever_it_sends() {
        let t = Instant::now();
        let mut schedule = FrameSchedule::new();
        assert_eq!(
            said(schedule.on_send(scene(5), forced(t))),
            (true, true, true, true, false)
        );
        assert_eq!(schedule, FrameSchedule::new(), "a forced scene is never in flight");

        let _ = schedule.on_send(scene(6), pass(t));
        assert_eq!(
            said(schedule.on_send(VALUES, forced(t))),
            (true, true, true, true, false)
        );
        assert_eq!(schedule, FrameSchedule::new());

        let _ = schedule.on_send(scene(7), pass(t));
        assert_eq!(
            said(schedule.on_send(NOTHING, forced(t))),
            (false, false, true, true, false),
            "nothing to send, and still in step with what is on its way"
        );
        assert_eq!(schedule, FrameSchedule::new());
    }

    /// Rule 6: the first transaction after an in-flight scene lands still routes through the
    /// scene builder and flushes; subsequent ones route directly.
    /// Mutation: clearing `self.queued` in `on_published` lets it overtake queued work.
    #[test]
    fn after_the_scene_landed_the_next_transaction_still_takes_the_queue() {
        let t = Instant::now();
        let mut schedule = FrameSchedule::new();
        let _ = schedule.on_send(scene(5), pass(t));
        let _ = schedule.on_send(VALUES, pass(t));
        assert!(schedule.on_published(|_| Some(Epoch(5))));
        assert!(schedule.unsettled(), "the queue is not known empty");
        assert_eq!(
            said(schedule.on_send(VALUES, pass(t))),
            (true, true, true, true, false)
        );
        assert_eq!(
            said(schedule.on_send(VALUES, pass(t))),
            (true, false, true, true, false)
        );
    }

    /// Rule 7: stalled scenes past `VALVE` force a flush on the next pass; idle schedules never
    /// trigger the valve.
    /// Mutation: `>=` -> `>` or dropping `|| valve` in `(true, false)` breaks stalled flush handling.
    #[test]
    fn a_scene_in_flight_too_long_is_waited_for_and_an_idle_window_asks_nothing() {
        let t = Instant::now();
        let just_before = t + FrameSchedule::VALVE - Duration::from_millis(1);
        let after = t + FrameSchedule::VALVE;

        let idle = FrameSchedule::new();
        assert!(!idle.valve_due(t + Duration::from_secs(3600)), "nothing in flight, nothing due");

        let mut schedule = FrameSchedule::new();
        assert!(schedule.on_send(scene(5), pass(t)).arm_valve);
        assert!(!schedule.valve_due(just_before));
        assert!(schedule.valve_due(after));
        // A pass before the time does not wait ...
        assert_eq!(
            said(schedule.on_send(NOTHING, woken(just_before))),
            (false, false, false, true, false)
        );
        // ... the valve pass flushes even with an empty shape,
        assert_eq!(
            said(schedule.on_send(NOTHING, woken(after))),
            (false, false, true, true, false)
        );
        assert!(!schedule.valve_due(after + Duration::from_secs(3600)), "one pass, then nothing");

        // ... and with a transaction.
        let mut schedule = FrameSchedule::new();
        let _ = schedule.on_send(scene(5), pass(t));
        assert_eq!(
            said(schedule.on_send(VALUES, pass(after))),
            (true, true, true, true, false)
        );
        assert_eq!(schedule, FrameSchedule::new());

        // Synchronous scenes and unqueued transactions do not arm the valve.
        let mut schedule = FrameSchedule::new();
        assert!(!schedule.on_send(scene(5), forced(t)).arm_valve);
        assert!(!schedule.on_send(VALUES, pass(t)).arm_valve);
        assert!(!schedule.valve_due(t + Duration::from_secs(3600)));
    }

    /// Calling `waited_outside_a_pass` resets in-flight state; omitting it safely over-routes
    /// through the scene builder until the next forced flush.
    /// Mutation: leaving `queued` set or breaking `forced_sync` reset fails.
    #[test]
    fn a_wait_outside_a_pass_settles_the_schedule_and_without_the_word_it_errs_safely() {
        let t = Instant::now();
        let mut told = FrameSchedule::new();
        let _ = told.on_send(scene(5), pass(t));
        let _ = told.on_send(VALUES, pass(t));
        told.waited_outside_a_pass();
        assert_eq!(told, FrameSchedule::new());
        assert!(!told.valve_due(t + FrameSchedule::VALVE), "nothing in flight: no valve");
        assert_eq!(
            said(told.on_send(VALUES, pass(t))),
            (true, false, true, true, false)
        );

        let mut not_told = FrameSchedule::new();
        let _ = not_told.on_send(scene(5), pass(t));
        // The release sent its own list at the next epoch and waited; the
        // schedule was not told.
        assert_eq!(
            said(not_told.on_send(VALUES, pass(t))),
            (true, true, false, false, false),
            "over-cautious: behind a scene that has landed"
        );
        // A frame the renderer took in reports the release's epoch, past the
        // scene's: landed.
        assert!(not_told.on_published(|_| Some(Epoch(6))));
        // The pass after the window is shown again is forced: it waits, and
        // the schedule is what is true.
        assert_eq!(
            said(not_told.on_send(scene(7), forced(t))),
            (true, true, true, true, false)
        );
        assert_eq!(not_told, FrameSchedule::new());
    }

    /// The state a schedule is in, for the table below.
    #[derive(Debug, Clone, Copy, PartialEq, Eq)]
    enum Was {
        Settled,
        /// The scene landed, something may still be queued.
        Queued,
        /// A scene in flight, sent just now.
        Flying,
        /// A scene in flight for the valve's time.
        Stale,
    }

    fn schedule_that(was: Was, now: Instant) -> FrameSchedule {
        let mut schedule = FrameSchedule::new();
        match was {
            Was::Settled => {}
            Was::Queued => {
                let _ = schedule.on_send(scene(5), pass(now));
                assert!(schedule.on_published(|_| Some(Epoch(5))));
            }
            Was::Flying => {
                let _ = schedule.on_send(scene(5), pass(now));
            }
            Was::Stale => {
                let _ = schedule.on_send(scene(5), pass(now - FrameSchedule::VALVE));
            }
        }
        schedule
    }

    /// Exhaustive 48-case truth-table check of `on_send` across all states, shapes, `forced_sync`,
    /// and `frame_waiting`. Mutation: any changed `on_send` arm mismatches a case.
    #[test]
    fn every_decision_is_the_one_the_rules_name() {
        // Some time after the process started, so that `now - VALVE` exists.
        let now = Instant::now() + FrameSchedule::VALVE + FrameSchedule::VALVE;
        for was in [Was::Settled, Was::Queued, Was::Flying, Was::Stale] {
            for (shape, what) in [(NOTHING, "nothing"), (VALUES, "values"), (scene(6), "scene")] {
                for forced_sync in [false, true] {
                    for frame_waiting in [false, true] {
                        let mut schedule = schedule_that(was, now);
                        let got = schedule.on_send(
                            shape,
                            FramePass {
                                forced_sync,
                                frame_waiting,
                                now,
                            },
                        );
                        let case = format!(
                            "{was:?}, {what}, forced {forced_sync}, waiting {frame_waiting}"
                        );

                        // Does the pass wait?
                        let waits = match (what, was) {
                            ("nothing", Was::Settled) => false,
                            ("nothing", Was::Queued | Was::Flying) => forced_sync,
                            ("nothing", Was::Stale) => true,
                            ("values", Was::Settled | Was::Queued | Was::Stale) => true,
                            ("values", Was::Flying) => forced_sync,
                            ("scene", Was::Settled | Was::Queued) => forced_sync,
                            ("scene", Was::Flying | Was::Stale) => true,
                            _ => unreachable!(),
                        };
                        assert_eq!(got.flush, waits, "{case}: flush");
                        assert_eq!(got.send, what != "nothing", "{case}: send");
                        assert_eq!(got.render, waits || frame_waiting, "{case}: render");
                        // Behind what is on its way, and a list always.
                        let queue = match what {
                            "nothing" => false,
                            "values" => was != Was::Settled,
                            _ => true,
                        };
                        assert_eq!(got.through_scene_builder, queue, "{case}: queue");
                        let takes_off = what == "scene" && !waits;
                        assert_eq!(got.arm_valve, takes_off, "{case}: valve");

                        // What is in flight afterwards.
                        let after = if waits {
                            None
                        } else if takes_off {
                            Some((VIEW, Epoch(6)))
                        } else {
                            schedule_that(was, now).scene_in_flight()
                        };
                        assert_eq!(schedule.scene_in_flight(), after, "{case}: in flight");
                        let unsettled = !waits && (what != "nothing" || was != Was::Settled);
                        assert_eq!(schedule.unsettled(), unsettled, "{case}: unsettled");
                    }
                }
            }
        }
    }

    /// One step of a window's life, for the walk below.
    #[derive(Debug, Clone, Copy)]
    enum Step {
        /// A pass with a transaction without a list, as its builder routed
        /// it: straight to the render backend.
        Values,
        /// A pass with a display list.
        Scene,
        /// A pass with a display list that must be in step (a resize).
        ForcedScene,
        /// Scene builder finishes the queued scene and the renderer publishes the frame on a woken pass.
        SceneLands,
        /// The valve's time goes by.
        TwoSeconds,
    }

    /// Exhaustively checks all `5^6 = 15,625` 6-step execution sequences for in-order application,
    /// single in-flight scene bound, and queue settlement on flush.
    /// Mutations: breaking rule 3, rule 4, or rule 6 fails a sequence.
    #[test]
    fn nothing_overtakes_and_one_scene_flies_in_every_sequence_of_six_steps() {
        const STEPS: [Step; 5] = [
            Step::Values,
            Step::Scene,
            Step::ForcedScene,
            Step::SceneLands,
            Step::TwoSeconds,
        ];
        let start = Instant::now();
        let mut walked = 0u32;
        for code in 0..5usize.pow(6) {
            let mut schedule = FrameSchedule::new();
            let mut wires = Wires::<()>::new();
            let mut now = start;
            let mut epoch = 1u32;
            let mut landed = 0u32;
            let mut digits = code;
            let mut sequence = Vec::new();
            for _ in 0..6 {
                let step = STEPS[digits % 5];
                digits /= 5;
                sequence.push(step);
                match step {
                    Step::Values | Step::Scene | Step::ForcedScene => {
                        let shape = if matches!(step, Step::Values) {
                            VALUES
                        } else {
                            epoch += 1;
                            scene(epoch)
                        };
                        let said = schedule.on_send(
                            shape,
                            FramePass {
                                forced_sync: matches!(step, Step::ForcedScene),
                                frame_waiting: false,
                                now,
                            },
                        );
                        let takes_queue = said.through_scene_builder || shape.scene.is_some();
                        assert!(
                            takes_queue || !wires.anything_queued(),
                            "{sequence:?}: sent straight to the render backend past the queue"
                        );
                        let _ = wires.send(takes_queue, shape.scene.is_some(), ());
                        if said.flush {
                            wires.drain();
                            landed = epoch;
                            assert!(!schedule.unsettled(), "{sequence:?}: a wait settles all");
                        }
                    }
                    Step::SceneLands => {
                        if let Some((_, flying)) = schedule.scene_in_flight() {
                            wires.drain_through_the_scene();
                            landed = flying.0;
                        }
                        let said = schedule.on_send(
                            NOTHING,
                            FramePass {
                                forced_sync: false,
                                frame_waiting: true,
                                now,
                            },
                        );
                        if said.flush {
                            wires.drain();
                        }
                        assert!(said.render, "{sequence:?}: a woken pass draws");
                        let _ = schedule.on_published(|_| Some(Epoch(landed)));
                        assert_eq!(schedule.scene_in_flight(), None, "{sequence:?}");
                    }
                    Step::TwoSeconds => now += FrameSchedule::VALVE,
                }
                assert!(wires.in_order(), "{sequence:?}: applied out of order");
                assert!(wires.scenes_queued() <= 1, "{sequence:?}: two scenes in flight");
                assert_eq!(
                    wires.scenes_queued() == 1,
                    schedule.scene_in_flight().is_some(),
                    "{sequence:?}: the schedule knows what is in flight"
                );
                assert!(
                    schedule.unsettled() || !wires.anything_queued(),
                    "{sequence:?}: something is queued and the schedule calls it settled"
                );
            }
            walked += 1;
        }
        assert_eq!(walked, 15_625);
    }
}
