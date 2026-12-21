---
slug: animations/timers
title: Timers
language: en
canonical_slug: animations/timers
audience: external
maturity: wip
guide_order: 101
topic_only: false
short_desc: Timers, threads, and scheduled work
prerequisites: [hello-world, events]
tracked_files:
  - core/src/task.rs
  - layout/src/timer.rs
  - layout/src/callbacks.rs
last_generated_rev: 7ecd570e4c0c3584e5107e770058c16cb59fa6e7
generated_at: 2026-05-02T06:00:00Z
default-search-keys:
  - Timer
  - TimerId
  - TimerCallback
  - TimerCallbackInfo
  - TimerCallbackReturn
  - TerminateTimer
  - Instant
  - Duration
  - RefAny
  - CallbackInfo
  - Update
  - add_timer
  - remove_timer
---

# Timers

## Introduction

A `Timer` runs on the UI thread on a configured schedule, registered and removed from callbacks. The event loop wakes to fire it, passing user `RefAny` state and a `TimerCallbackInfo` containing the frame timestamp, call counter, and `CallbackInfo`.

```rust,no_run
use azul::prelude::*;
use azul::time::{Duration, SystemTimeDiff};

extern "C" 
fn tick(_: RefAny, _: TimerCallbackInfo) -> TimerCallbackReturn {
    TimerCallbackReturn::continue_and_refresh_dom()
}

extern "C" 
fn on_click(mut data: RefAny, mut info: CallbackInfo) -> Update {

    let timer = Timer::create(
        data.clone(), tick, info.get_system_time_fn()
    ).with_interval(Duration::System(
        SystemTimeDiff::from_millis(16)
    ));
    
    info.add_timer(TimerId::unique(), timer);

    Update::DoNothing
}
```

## When to reach for a timer

- React to input (`click`, `hover`, key): use an event filter (see [events](../events.md)).
- Periodic frame ticks: use a timer with interval `16ms` returning `TimerCallbackReturn::continue_and_refresh_dom()`.
- Deferred one-shot execution: set `with_delay(d)` and return `TerminateTimer::Terminate` on fire.
- Blocking I/O or heavy CPU work: spawn a background thread (see [background-tasks](../data/background-tasks.md)), since timers run on the UI thread and block event processing.
- Property transitions and mount/unmount motion: use CSS `animation`, `-azul-animation-in`, and `-azul-animation-out` (see [animations](../animations.md)); use timers when motion depends on custom simulation math.

## The signature

```rust,ignore
pub type TimerCallbackType = extern "C" fn(
    RefAny,
    TimerCallbackInfo,
) -> TimerCallbackReturn;
```

`RefAny` is the state passed to `Timer::create`. The return struct combines `Update` and `TerminateTimer`:

```rust,ignore
pub struct TimerCallbackReturn {
    pub should_update: Update,
    pub should_terminate: TerminateTimer,
}
```

`Update` is `DoNothing`, `RefreshDom`, or `RefreshDomAllWindows`; `TerminateTimer` is `Continue` or `Terminate`. Helper constructors:

```rust,ignore
TimerCallbackReturn::continue_unchanged()        // keep ticking, no relayout
TimerCallbackReturn::continue_and_refresh_dom()  // keep ticking, re-run layout
TimerCallbackReturn::terminate_unchanged()       // stop, no relayout
TimerCallbackReturn::terminate_and_refresh_dom() // stop, re-run layout
```

## TimerCallbackInfo

Fields on `TimerCallbackInfo`:

- `call_count: usize`: invocation index starting at `0`.
- `frame_start: Instant`: monotonic timestamp captured before invocation. Compute time-based progress from `frame_start`.
- `is_about_to_finish: bool`: `true` on the final call when `with_timeout` expires.
- `node_id: OptionDomNodeId`: attached node ID, if any.
- `callback_info: CallbackInfo`: full callback API surface.

`TimerCallbackInfo` exposes `get_attached_node_size`, `get_attached_node_position`, `update_all_image_callbacks`, `trigger_virtual_view_rerender`, and `log`. Operations such as `add_timer`, `remove_timer`, `add_thread`, `remove_thread`, `modify_window_state`, and `scroll_to` live on `info.callback_info`. Mutations are applied after the callback returns.

## Scheduling a timer

Construct a timer with state, callback, and `info.get_system_time_fn()`:

```rust,ignore
pub fn create<C: Into<TimerCallback>>(
    refany: RefAny,
    callback: C,
    get_system_time_fn: GetSystemTimeCallback,
) -> Self
```

Builder modifiers:

```rust,ignore
impl Timer {
    pub fn with_delay(self, delay: Duration) -> Self;       // wait before first fire
    pub fn with_interval(self, interval: Duration) -> Self; // gap between fires
    pub fn with_timeout(self, timeout: Duration) -> Self;   // stop after this much elapsed
}
```

Without a timeout, timers repeat until returning `TerminateTimer::Terminate` or removal via `remove_timer`.

```rust,no_run
use azul::prelude::*;
use azul::time::{Duration, SystemTimeDiff};

extern "C" 
fn tick(_: RefAny, _: TimerCallbackInfo) -> TimerCallbackReturn {
    TimerCallbackReturn::continue_and_refresh_dom()
}

extern "C" 
fn on_click(mut data: RefAny, mut info: CallbackInfo) -> Update {
    
    // Run timer after 500ms delay from now, then every 16ms, 
    // for at most 5 seconds.

    let initial_delay = SystemTimeDiff::from_millis(500);
    let interval = SystemTimeDiff::from_millis(16);
    let timeout = SystemTimeDiff::from_secs(5);
    
    let timer = Timer::create(
        data.clone(), 
        tick, 
        info.get_system_time_fn()
    )
    .with_delay(Duration::System(initial_delay))
    .with_interval(Duration::System(interval))
    .with_timeout(Duration::System(timeout));

    info.add_timer(TimerId::unique(), timer);
    
    Update::DoNothing
}
```

## Stopping a timer

1. Return `TerminateTimer::Terminate` from the callback.
2. Configure `with_timeout(...)`; on expiration `is_about_to_finish` is `true` on the final call before termination.
3. Call `info.remove_timer(timer_id)` from any callback.

## TimerId — the handle

The runtime reserves low IDs for built-in timers (caret blink, scroll momentum, drag autoscroll, tooltips). Create timer IDs with `TimerId::unique()`:

```rust,ignore
let id = TimerId::unique();
```

## Duration and Instant

`Instant` and `Duration` have `System` (`std::time`) and `Tick` variants. Keep both operands in the same variant (`frame_start` uses the runtime's time source).

```rust,ignore
use azul::time::{Duration, SystemTimeDiff};

Duration::System(SystemTimeDiff::from_millis(16))    // 60 fps tick
Duration::System(SystemTimeDiff::from_millis(500))   // 0.5 s
Duration::System(SystemTimeDiff::from_secs(5))       // 5 s
Duration::System(SystemTimeDiff::from_nanos(16_667_000)) // 60 fps, exact
```

`Instant::linear_interpolate(start, end) -> f32` computes a clamped `0.0..=1.0` progress fraction for custom animations alongside [animations](../animations.md).

## Timers that re-render images, not the DOM

When animating pixels in a GL texture or image buffer without changing DOM structure, skip relayout and call:

- `info.update_all_image_callbacks()` with `TimerCallbackReturn::continue_unchanged()` to redraw image callbacks.
- `info.trigger_virtual_view_rerender(dom_id, node_id)` to re-invoke a specific virtual view.

## Common patterns

### Run once after a delay

```rust,no_run
use azul::prelude::*;
use azul::time::{Duration, SystemTimeDiff};

extern "C" 
fn run_once(_: RefAny, _: TimerCallbackInfo) -> TimerCallbackReturn {
    // ... do the deferred work ...
    TimerCallbackReturn::terminate_and_refresh_dom()
}

extern "C" fn on_click(mut data: RefAny, mut info: CallbackInfo) -> Update {
    
    let timer = Timer::create(
        data.clone(), 
        run_once, 
        info.get_system_time_fn()
    )
    .with_delay(Duration::System(SystemTimeDiff::from_millis(300)));
    
    info.add_timer(TimerId::unique(), timer);
    
    Update::DoNothing
}
```

### Tick at 60 fps until a flag flips

```rust,no_run
use azul::prelude::*;
use azul::time::{Duration, SystemTimeDiff};

struct State { running: bool }

extern "C" 
fn frame(mut data: RefAny, _: TimerCallbackInfo) -> TimerCallbackReturn {
    let state = data.downcast_ref::<State>().unwrap();
    if !state.running {
        TimerCallbackReturn::terminate_unchanged()
    } else {
        TimerCallbackReturn::continue_and_refresh_dom()
    }
}

extern "C" 
fn on_click(mut data: RefAny, mut info: CallbackInfo) -> Update {
    
    let timer = Timer::create(
        data.clone(), 
        frame, 
        info.get_system_time_fn()
    )
    .with_interval(Duration::System(SystemTimeDiff::from_millis(16)));
    
    info.add_timer(TimerId::unique(), timer);

    Update::DoNothing
}
```

### Cancel from somewhere else

Stash the `TimerId` in your model when you create the timer; remove it from any callback that owns the model.

```rust,no_run
use azul::prelude::*;

struct State { spinner_timer: Option<TimerId> }

extern "C" 
fn on_cancel(mut data: RefAny, mut info: CallbackInfo) -> Update {
    let mut state = data.downcast_mut::<State>().unwrap();
    if let Some(id) = state.spinner_timer.take() {
        info.remove_timer(id);
    }
    Update::RefreshDom
}
```

## Limits

- Timers fire on the UI thread. A callback that takes 50 ms blocks input for 50 ms.
- Tick precision is bounded by the platform timer resolution and by competing input. Don't expect sub-millisecond accuracy.
- A timer's `RefAny` is held alive by the framework until the timer terminates. A timer that holds the only reference to your model keeps the model alive for the lifetime of the timer.
- The schedule is enforced per tick, not per millisecond. If a system stall bunches several ticks together, the callback fires once per tick. Compute deltas from `frame_start`, not from `call_count`.
