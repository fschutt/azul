---
slug: animations/zombie-animations
title: Zombie Animations
language: en
canonical_slug: animations/zombie-animations
audience: external
maturity: wip
guide_order: 102
topic_only: false
short_desc: Exit animations, the retained subtree they run on, and native per-frame animation functions
prerequisites: [animations, dom/reconciliation]
tracked_files:
  - core/src/resources.rs
  - core/src/animation.rs
  - layout/src/window.rs
  - layout/src/callbacks.rs
  - css/src/props/basic/animation.rs
last_generated_rev: e33ef81cc56d8a7dac357d6c0610ff5e26d02e26
generated_at: 2026-08-20T00:00:00Z
default-search-keys:
  - ZombieAnimCallback
  - ZombieAnimInfo
  - ZombieFrame
  - AnimationFunction
  - StyleAnimation
  - AnimationTiming
  - AnimationIterationCount
  - TimerCallbackInfo
  - RefAny
---

# Zombie Animations

An exit animation animates a node after a DOM rebuild removes it from layout. When `-azul-animation-out` is declared on an unmounting node, the window retains the previous frame's layout result (the zombie) for the exit duration.

```css
.sidebar {
    -azul-animation-in:  slideInLeft 220ms spring;
    -azul-animation-out: slideOutLeft 180ms ease-in;
}
@keyframes slideOutLeft {
    from { transform: translateX(0); }
    to   { transform: translateX(-100%); opacity: 0; }
}
```

## Retention is opt-in

Nodes without `-azul-animation-out` unmount immediately without retaining a copy. Retention also requires a valid resolved name (`@keyframes` block or attached animation callback) and a previously laid-out rect.

## The zombie owns the frame it animates

When any node exits with a valid `-azul-animation-out`, the previous frame's layout result is moved out of the live window results into the zombie:

- **Hit-testing skips it**: input only traverses the live tree, so clicks never hit unmounting elements.
- **Scroll offsets freeze**: retained nodes preserve their scroll position at unmount.
- **Single cleanup**: the retained tree is dropped when the track finishes.

`infinite` on `-azul-animation-out` clamps to one iteration; `-azul-animation-in` runs indefinitely when set to `infinite`.

## Clipping

By default, an exit clips to its retained rect so translating elements do not overlap neighboring layout. Add `no-clip` to disable clipping:

```css
-azul-animation-out: flyAway 400ms ease-out no-clip;
```

Native animation functions override this per frame via `ZombieFrame::clip_to_frozen_rect`.

## Remounting mid-exit

If a node with the same reconciliation key remounts while its zombie is still animating out, the zombie is dropped and the live node animates from the zombie's current position and velocity using `-azul-animation-in` (or by reversing the out-track). Unmounting mid-enter starts `-azul-animation-out` from the current in-flight state.

## Native animation functions

When frames must be computed dynamically rather than declared in `@keyframes`, attach a function to the node with `Dom::with_animation_callback` and reference its name from CSS:

```rust,ignore
use azul::prelude::*;

extern "C" fn shrink_out(
    _data: &mut RefAny,
    _info: &mut TimerCallbackInfo,
    z: &ZombieAnimInfo,
) -> ZombieFrame {
    // `z.t` is RAW LINEAR progress; the engine does not pre-apply easing to
    // native functions. `evaluate` applies the curve the CSS asked for.
    let eased = z.timing.evaluate(z.t);
    ZombieFrame {
        translate_x: -z.rect.size.width * eased,
        translate_y: 0.0,
        opacity: 1.0 - eased,
        width: OptionF32::Some(z.rect.size.width * (1.0 - eased)),
        clip_to_frozen_rect: true,
    }
}

fn sidebar() -> Dom {
    Dom::create_div()
        .with_class("sidebar".into())
        .with_animation_callback(
            "shrinkOut".into(),
            ZombieAnimCallback { cb: shrink_out as usize },
            RefAny::new(()),
        )
}
```

```css
.sidebar { -azul-animation-out: shrinkOut 300ms ease-in-out; }
```

Callbacks attach directly to `NodeData`, keeping motion self-contained inside components. Stylesheet `@keyframes` blocks resolve before attached callbacks when both share a name.

### What the function receives

`ZombieAnimInfo`:

| Field | What it is |
| --- | --- |
| `styled_dom`, `node_id` | Borrowed tree (retained for exit, live for enter) and node index. |
| `rect`, `viewport`, `dpi_factor` | Retained or solved rect, container viewport, and scale factor. |
| `t` | Raw linear progress in `0.0..=1.0`. |
| `timing` | Parsed timing function from CSS; evaluate with `timing.evaluate(t)`. |
| `velocity_x`, `velocity_y` | Entry velocity in logical px/s. |

Each call also receives `&mut TimerCallbackInfo` (giving mutable access to `callback_info`, layout queries, and queued mutations).

### What it returns

`ZombieFrame` sets absolute per-frame values:

- `translate_x` / `translate_y`: offset in logical px from the node origin.
- `opacity`: frame alpha (`0.0` skips painting).
- `width`: left-anchored painted width for exits (`OptionF32::None` keeps retained width; ignored on enters).
- `clip_to_frozen_rect`: per-frame override for clipping exits to their retained rect (ignored on enters).

## Cost

Zombies that only animate translation or opacity skip re-layout. Tracks that alter `width` re-solve the retained tree per frame and increment `LayoutWindow::zombie_relayouts`.

## Cross-references

- [Animations](../animations.md): the `animation` and `-azul-animation-*`
  properties, timing keywords, and `@keyframes`.
- [Reconciliation](../dom/reconciliation.md): the identity that lets a
  remount recognise its own zombie.
- [Timers](timers.md): `TimerCallbackInfo`, which every animation function
  receives in full.
