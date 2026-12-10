# Optical sizes on a screen: the steps

A window draws a variable face that has an `opsz` axis at one of 13 optical sizes. It no longer draws it at the font size in whole CSS px. A PDF still uses the exact size.

## Why

`font-optical-sizing: auto` of CSS Fonts 4 sets `opsz` to the used font size. Every optical size is another static instance of the face.

- The system font of macOS and iOS (`SFNS.ttf`, `opsz` 17 to 96) is such a face.
- One instance costs about 12 ms of CPU on a desktop and several times that on a phone.
- A window with text from 17 px to 28 px made up to twelve instances. The cache keeps at most 32 per face.

## The steps

`8, 10, 12, 14, 17, 20, 24, 28, 36, 48, 72, 96, 144`

The size is moved to the nearest step. Halfway between two steps it goes to the smaller one: 22 px is drawn at 20, and 13 px at 12. A size below 8 is drawn at 8, and a size above 144 at 144. The face clamps the result to its own axis as before.

An app that sets text at 17, 20, 22 and 28 px (the type scale of Apple) needs three instances now, not four. The sizes from 8 to 40 px are nine steps.

## Where it applies

- The windows of a running app. The dll turns on `TextSettings::quantize_optical_size` in `App::create`.
- `AZ_OPTICAL_SIZE_STEPS=0` (or `false`) turns it off. Any other value turns it on, also for a host that is not a screen.

## Where it does not apply

- `TextSettings::default()`, so a PDF writer, a tool and a test draw the exact size.
- The pages of a window. `FontManager::clone_shared_for_pages` copies the manager of a window with the switch off and without the chains the window resolved. The PDF functions of the dll (`Pdf::from_dom_in_callback` and the others that take the fonts of a window) and `LayoutWindow::query_pagination` use it.
- An explicit `"opsz"` of `font-variation-settings`. The author's value is never moved.
- `font-optical-sizing: none`. The face is drawn at the default of its axis, as before.

## Deviation from the specification

CSS Fonts 4 says that `auto` is the used size. A screen moves it to a step. Up to 28 px the step is at most 2 px away, up to 36 px at most 4 px. Headings from 48 px up can be drawn at a step up to 24 px away, where the design of a face changes slowly with the size.
