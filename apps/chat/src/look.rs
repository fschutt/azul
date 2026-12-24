//! AzChat's look: one stylesheet for the whole window, light and dark, and the small pieces every part is built from (an icon button,
//! a face, a count). The parts (`ui_*`) name classes; what a class looks like is said here and nowhere else.
//!
//! The sizes of the text are in `rem` (the person's text size counts), the sizes of boxes in px: a row that holds words has a least
//! height and grows with them, an icon or initials in a box of one size grow by a fifth at most (`--azul-text-scale-max`).

use azul::{css::Css, dom::{AccessibilityInfo, AccessibilityRole}, image::ImageRef, prelude::*, str::String as AzString};
use azul_appkit::{
    l10n::t,
    pieces::{clickable_as, text},
};

use crate::{
    actions::{self, Action},
    nav,
};

/// The colours of one mode.
struct Palette {
    rail: &'static str,
    column: &'static str,
    main: &'static str,
    pane: &'static str,
    /// What lies over the window: menus, dialogs, the tools of a message.
    raised: &'static str,
    field: &'static str,
    hover: &'static str,
    picked: &'static str,
    line: &'static str,
    ink: &'static str,
    strong: &'static str,
    muted: &'static str,
    faint: &'static str,
    accent: &'static str,
    accent_soft: &'static str,
    mention: &'static str,
    mention_edge: &'static str,
    red: &'static str,
    green: &'static str,
    grey: &'static str,
    scrim: &'static str,
    shadow: &'static str,
}

static DARK: Palette = Palette {
    rail: "#131418",
    column: "#1a1c21",
    main: "#222429",
    pane: "#1d1f24",
    raised: "#2b2e35",
    field: "#2d3038",
    hover: "#292c32",
    picked: "#33363e",
    line: "#30333a",
    ink: "#dcdee2",
    strong: "#f6f7f8",
    muted: "#9a9ea8",
    faint: "#70747e",
    accent: "#3d9be9",
    accent_soft: "#23394d",
    mention: "#38321f",
    mention_edge: "#e3a72f",
    red: "#e5484d",
    green: "#3fb068",
    grey: "#7c808a",
    scrim: "rgba(0, 0, 0, 0.55)",
    shadow: "rgba(0, 0, 0, 0.45)",
};

static LIGHT: Palette = Palette {
    rail: "#dde0e6",
    column: "#eceef2",
    main: "#ffffff",
    pane: "#f5f6f8",
    raised: "#ffffff",
    field: "#eceef2",
    hover: "#f3f4f6",
    picked: "#d6dae1",
    line: "#dfe2e7",
    ink: "#2c2e34",
    strong: "#0d0e11",
    muted: "#5f636e",
    faint: "#8a8e98",
    accent: "#1673c4",
    accent_soft: "#dcebf9",
    mention: "#fdf4dc",
    mention_edge: "#d9961a",
    red: "#d9363c",
    green: "#2a9850",
    grey: "#8f939d",
    scrim: "rgba(20, 22, 28, 0.38)",
    shadow: "rgba(20, 22, 28, 0.20)",
};

/// The letters of the window: a plain sans, the one the system is drawn in where it has a name.
pub(crate) const LETTERS: &str = "\"SF Pro Text\", \"Segoe UI Variable Text\", \"Segoe UI\", Roboto, Cantarell, Ubuntu, \"Noto Sans\", \
                                 \"Helvetica Neue\", \"DejaVu Sans\", sans-serif";

/// The ground of the window under everything: what is seen beside the bars of a phone.
#[must_use]
pub(crate) const fn ground(dark: bool, phone: bool) -> &'static str {
    let palette = if dark { &DARK } else { &LIGHT };
    if phone {
        palette.main
    } else {
        palette.rail
    }
}

/// How many colours names have ([`tone_of`]).
const TONES: usize = 8;
/// A name's colour in the dark and in the light mode, and the face behind initials.
static TONE: [(&str, &str, &str); TONES] = [
    ("#6cb8f0", "#1a6fb5", "#2f7fc4"),
    ("#58c9a7", "#0f7d60", "#1f9474"),
    ("#e58fb8", "#b13a74", "#c4528a"),
    ("#b79cf2", "#6b4bc4", "#7f61d1"),
    ("#ecab5c", "#a8620f", "#c47a22"),
    ("#ee8577", "#bb4335", "#cc5647"),
    ("#a4c867", "#567c17", "#6c942b"),
    ("#69cbd6", "#13747f", "#238d99"),
];

/// The colour of a person: the same for the same device on every computer.
#[must_use]
pub(crate) fn tone_of(device: &str) -> usize {
    // FNV-1a, then stirred: ids that differ in one letter get colours that have nothing to do with each other
    let sum = device.bytes().fold(2_166_136_619_u32, |h, b| (h ^ u32::from(b)).wrapping_mul(16_777_619));
    let sum = (sum ^ (sum >> 15)).wrapping_mul(0x85eb_ca6b);
    (sum ^ (sum >> 13)) as usize % TONES
}

/// The window's stylesheet in the dark or the light mode.
#[must_use]
pub(crate) fn sheet(dark: bool) -> Css {
    Css::from_string(sheet_text(dark))
}

/// [`sheet`] as text: `$name` stands for a colour of the palette.
fn sheet_text(dark: bool) -> String {
    let p = if dark { &DARK } else { &LIGHT };
    let mut out = String::with_capacity(SHEET.len() + 4_096);
    let colours: [(&str, &str); 23] = [
        ("letters", LETTERS),
        ("rail", p.rail),
        ("column", p.column),
        ("main", p.main),
        ("pane", p.pane),
        ("raised", p.raised),
        ("field", p.field),
        ("hover", p.hover),
        ("picked", p.picked),
        ("line", p.line),
        ("ink", p.ink),
        ("strong", p.strong),
        ("muted", p.muted),
        ("faint", p.faint),
        ("accentsoft", p.accent_soft),
        ("accent", p.accent),
        ("mentionedge", p.mention_edge),
        ("mention", p.mention),
        ("red", p.red),
        ("green", p.green),
        ("grey", p.grey),
        ("scrim", p.scrim),
        ("shadow", p.shadow),
    ];
    let mut rest = SHEET;
    while let Some(at) = rest.find('$') {
        out.push_str(&rest[..at]);
        rest = &rest[at + 1..];
        let end = rest.find(|c: char| !c.is_ascii_lowercase()).unwrap_or(rest.len());
        let colour = colours.iter().find(|(name, _)| *name == &rest[..end]).map_or("", |(_, c)| *c);
        out.push_str(colour);
        rest = &rest[end..];
    }
    out.push_str(rest);
    for (i, (night, day, face)) in TONE.iter().enumerate() {
        let ink = if dark { night } else { day };
        out.push_str(&format!(".c-ink{i} {{ color: {ink}; }}\n.c-bg{i} {{ background: {face}; }}\n"));
    }
    out
}

/// The stylesheet. A class that begins with `p-` is a phone's.
const SHEET: &str = r"
.c-root { display: flex; flex-direction: column; width: 100%; height: 100%; min-height: 0px; background: $rail; color: $ink;
  font-family: $letters; font-size: 0.9375rem; line-height: 1.375; position: relative; }
.c-bar { display: flex; flex-direction: row; align-items: center; justify-content: center; flex-shrink: 0;
  font-size: 0.8125rem; font-weight: 600; color: $muted; background: $rail; }
.c-barface { width: 18px; height: 18px; border-radius: 5px; margin-right: 8px; font-size: 0.5625rem; }
.c-frame { display: flex; flex-direction: row; flex-grow: 1; min-height: 0px; min-width: 0px; }
.c-ic { font-size: 20px; line-height: 1; }
.c-ib, .c-team, .c-face, .c-count, .c-mood, .c-play, .c-startic, .c-emptyic { --azul-text-scale-max: 1.2; }
.c-ib { display: flex; align-items: center; justify-content: center; width: 32px; height: 32px; border-radius: 7px; flex-shrink: 0;
  cursor: pointer; color: $muted; }
.c-ib:hover { background: $picked; color: $strong; }
.c-ib.on { color: $strong; }
.c-ib.red { color: $red; }
.c-ib.lit { color: $accent; }
.c-ib.small { width: 24px; height: 24px; border-radius: 5px; }
.c-ib.small .c-ic { font-size: 18px; }
.c-ib.idle { opacity: 0.45; }

.c-face { display: flex; align-items: center; justify-content: center; flex-shrink: 0; border-radius: 50%; color: #ffffff;
  font-weight: 600; overflow: hidden; }
.c-faceimg { width: 100%; height: 100%; border-radius: 50%; }
.c-facebox { position: relative; flex-shrink: 0; }
.c-dot { position: absolute; right: -2px; bottom: -2px; width: 13px; height: 13px; box-sizing: border-box; border-radius: 50%; border: 2px solid $column;
  background: $grey; }
.c-dot.on { background: $green; }
.c-dot.pane { border-color: $pane; }
.c-count { display: flex; align-items: center; justify-content: center; min-width: 18px; min-height: 18px; border-radius: 9px;
  padding: 0px 5px; background: $red; color: #ffffff; font-size: 0.6875rem; font-weight: 700; flex-shrink: 0; }

.c-rail { display: flex; flex-direction: column; align-items: center; width: 68px; flex-shrink: 0; overflow-y: auto; padding: 4px 0px 12px 0px;
  background: $rail; scrollbar-width: none; }
.c-railrow { display: flex; flex-direction: row; align-items: center; position: relative; width: 68px; height: 52px; flex-shrink: 0;
  justify-content: center; }
.c-mark { position: absolute; left: 0px; top: 22px; width: 4px; height: 8px; border-radius: 0px 4px 4px 0px; background: $strong; }
.c-mark.tall { top: 8px; height: 36px; }
.c-team { display: flex; align-items: center; justify-content: center; width: 44px; height: 44px; border-radius: 14px; cursor: pointer;
  color: #ffffff; font-weight: 700; font-size: 1rem; }
.c-team.plain { background: $column; color: $muted; }
.c-team.add { color: $green; }
.c-team.plain:hover { background: $accent; color: #ffffff; }
.c-team.plain .c-ic { font-size: 24px; }
.c-team.home.on { background: $accent; color: #ffffff; }
.c-railcount { display: flex; height: 22px; box-sizing: border-box; padding: 2px; margin-top: 30px; margin-left: -20px; border-radius: 11px; background: $rail; flex-shrink: 0; }
.c-railline { width: 32px; height: 2px; border-radius: 1px; background: $line; margin: 4px 0px; flex-shrink: 0; }

.c-column { display: flex; flex-direction: column; width: 244px; flex-shrink: 0; min-height: 0px; background: $column; }
.c-side { display: flex; flex-direction: column; flex-shrink: 0; min-height: 0px; }
.c-sidetop { display: flex; flex-direction: row; flex-grow: 1; min-height: 0px; }
.c-teamhead { display: flex; flex-direction: row; align-items: center; min-height: 48px; flex-shrink: 0; padding: 0px 10px 0px 16px;
  border-bottom: 1px solid $line; font-weight: 700; color: $strong; cursor: pointer; }
.c-teamhead:hover { background: $hover; }
.c-teamhead.still { cursor: default; }
.c-teamhead.still:hover { background: $column; }
.c-grow { flex-grow: 1; flex-shrink: 1; min-width: 0px; }
.c-cut { white-space: nowrap; overflow: hidden; text-overflow: ellipsis; min-width: 0px; }
.c-chans { display: flex; flex-direction: column; flex-grow: 1; min-height: 0px; overflow-y: auto; padding: 8px 8px 12px 8px;
  scrollbar-width: thin; scrollbar-color: $picked transparent; -azul-scrollbar-button: transparent; }
.c-jump { display: flex; flex-direction: row; align-items: center; min-height: 30px; margin: 0px 0px 4px 0px; padding: 0px 8px; border-radius: 6px;
  background: $rail; color: $muted; font-size: 0.8125rem; cursor: pointer; flex-shrink: 0; }
.c-sect { display: flex; flex-direction: row; align-items: center; min-height: 28px; margin-top: 10px; padding: 0px 2px 0px 4px; flex-shrink: 0;
  color: $muted; font-size: 0.75rem; font-weight: 600; }
.c-sectname { display: flex; flex-direction: row; align-items: center; flex-grow: 1; cursor: pointer; }
.c-sectname .c-ic { font-size: 16px; margin-right: 2px; }
.c-row { display: flex; flex-direction: row; align-items: center; position: relative; min-height: 34px; margin-bottom: 1px; padding: 0px 8px;
  border-radius: 7px; flex-shrink: 0; cursor: pointer; color: $muted; font-weight: 500; }
.c-row:hover { background: $picked; }
.c-row .c-ic { margin-right: 7px; color: $faint; }
.c-row.on { background: $picked; color: $strong; }
.c-row.new { color: $strong; font-weight: 700; }
.c-row.quiet { opacity: 0.65; }
.c-row.talk { min-height: 42px; }
.c-row .c-mark { left: -8px; top: 13px; }
.c-row .c-facebox { margin-right: 10px; }
.c-sub { display: flex; flex-direction: row; align-items: center; min-height: 28px; margin-left: 17px; padding: 0px 8px 0px 0px; flex-shrink: 0;
  cursor: pointer; color: $muted; font-size: 0.875rem; }
.c-sub:hover { color: $strong; }
.c-sub.on { color: $strong; font-weight: 600; }
.c-elbow { width: 12px; height: 14px; margin: -14px 6px 0px 0px; border-left: 2px solid $line; border-bottom: 2px solid $line;
  border-bottom-left-radius: 6px; flex-shrink: 0; }
.c-elbow.more { height: 28px; margin-top: -28px; }
.c-inside { display: flex; flex-direction: row; align-items: center; min-height: 30px; margin-left: 32px; padding: 0px 6px; flex-shrink: 0;
  border-radius: 6px; color: $muted; font-size: 0.875rem; }
.c-inside .c-facebox { margin-right: 8px; }

.c-me { display: flex; flex-direction: row; align-items: center; min-height: 54px; flex-shrink: 0; padding: 0px 8px; background: $pane;
  border-top: 1px solid $line; }
.c-mewho { display: flex; flex-direction: row; align-items: center; flex-grow: 1; min-width: 0px; padding: 5px 6px; margin-right: 4px;
  border-radius: 7px; cursor: pointer; }
.c-mewho:hover { background: $picked; }
.c-mewho .c-facebox { margin-right: 9px; }
.c-mename { font-size: 0.875rem; font-weight: 600; color: $strong; line-height: 1.2; }
.c-mestate { font-size: 0.75rem; color: $muted; line-height: 1.2; }

.c-main { display: flex; flex-direction: column; flex-grow: 1; flex-shrink: 1; min-width: 0px; min-height: 0px; background: $main; position: relative; }
.c-body { display: flex; flex-direction: row; flex-grow: 1; min-height: 0px; min-width: 0px; }
.c-head { display: flex; flex-direction: row; align-items: center; min-height: 48px; flex-shrink: 0; padding: 0px 10px 0px 16px;
  border-bottom: 1px solid $line; min-width: 0px; }
.c-headname { font-weight: 700; color: $strong; white-space: nowrap; overflow: hidden; text-overflow: ellipsis; min-width: 0px; flex-shrink: 1; }
.c-headic { margin-right: 8px; color: $faint; }
.c-topic { color: $muted; font-size: 0.8125rem; margin-left: 12px; padding-left: 12px; border-left: 1px solid $line; flex-grow: 1; flex-shrink: 1; }
.c-headtools { display: flex; flex-direction: row; align-items: center; flex-shrink: 0; margin-left: 8px; }
.c-search { display: flex; flex-direction: row; align-items: center; width: 172px; height: 28px; margin-left: 8px; padding: 0px 6px;
  border-radius: 6px; background: $field; color: $muted; flex-shrink: 0; }
.c-search .c-ic { font-size: 17px; }

.c-talk { display: flex; flex-direction: column; flex-grow: 1; flex-shrink: 1; min-width: 0px; min-height: 0px; position: relative; }
.c-list { display: flex; flex-direction: column; flex-grow: 1; min-height: 0px; min-width: 0px; overflow-x: hidden; overflow-y: auto; padding: 12px 0px 0px 0px;
  scrollbar-width: thin; scrollbar-color: $faint transparent; -azul-scrollbar-button: transparent; }
.c-gap { flex-shrink: 0; }
.c-gap.fill { flex-grow: 1; }
.c-msg { display: flex; flex-direction: row; align-items: flex-start; position: relative; padding: 2px 20px 2px 16px; min-width: 0px; flex-shrink: 0; }
.c-msg:hover { background: $hover; }
.c-msg.head { padding-top: 10px; }
.c-msg.hit { background: $accentsoft; }
.c-msg.me { background: $mention; border-left: 3px solid $mentionedge; padding-left: 13px; }
.c-gut { width: 40px; margin-right: 14px; flex-shrink: 0; display: flex; justify-content: center; }
.c-gut.side { justify-content: flex-start; }
.c-said { display: flex; flex-direction: column; flex-grow: 1; flex-shrink: 1; min-width: 0px; align-items: flex-start; }
.c-who { display: flex; flex-direction: row; align-items: baseline; }
.c-name { font-weight: 600; font-size: 0.9375rem; }
.c-time { font-size: 0.75rem; color: $faint; margin-left: 8px; }
.c-text { overflow-wrap: anywhere; white-space: pre-line; max-width: 100%; }
.c-text.kept { white-space: pre-wrap; }
.c-text.gone { font-style: italic; color: $faint; }
.c-text.waits { color: $faint; }
.c-note { font-size: 0.6875rem; color: $faint; margin-left: 5px; user-select: none; }
.c-at { color: $accent; background: $accentsoft; border-radius: 4px; padding: 0px 3px; font-weight: 600; }
.c-mood { font-size: 19px; line-height: 1; }
.c-quote { display: flex; flex-direction: row; align-items: center; margin-bottom: 2px; font-size: 0.8125rem; color: $muted; cursor: pointer;
  min-width: 0px; max-width: 100%; }
.c-quote:hover { color: $strong; }
.c-bend { width: 26px; height: 9px; margin: 9px 6px 0px -34px; border-left: 2px solid $grey; border-top: 2px solid $grey; border-top-left-radius: 6px;
  flex-shrink: 0; opacity: 0.6; }
.c-quote .c-facebox { margin-right: 5px; }
.c-quotename { font-weight: 600; margin-right: 6px; flex-shrink: 0; }
.c-day { display: flex; flex-direction: row; align-items: center; padding: 14px 20px 4px 16px; flex-shrink: 0; font-size: 0.75rem; font-weight: 600;
  color: $faint; }
.c-dayline { flex-grow: 1; height: 1px; background: $line; }
.c-dayname { padding: 0px 10px; }
.c-new { display: flex; flex-direction: row; align-items: center; padding: 4px 20px 0px 16px; flex-shrink: 0; }
.c-newline { flex-grow: 1; height: 1px; background: $red; }
.c-newtag { background: $red; color: #ffffff; font-size: 0.6875rem; font-weight: 700; border-radius: 5px; padding: 1px 6px; margin-left: 4px; }

.c-tools { display: none; flex-direction: row; align-items: center; position: absolute; right: 26px; top: 0px; height: 34px; padding: 0px 2px;
  border-radius: 9px; background: $raised; border: 1px solid $line; box-shadow: 0px 2px 8px $shadow; }
.c-toolstime { font-size: 0.6875rem; color: $faint; padding: 0px 5px 0px 8px; }
.c-msg:focus-visible { background: $hover; }
.c-tools .c-ib { width: 30px; height: 28px; }
.c-pills { display: flex; flex-direction: row; flex-wrap: wrap; margin-top: 4px; }
.c-pill { display: flex; flex-direction: row; align-items: center; min-height: 26px; padding: 0px 8px; margin: 0px 4px 4px 0px; border-radius: 13px;
  background: $field; border: 1px solid $field; font-size: 0.8125rem; font-weight: 600; color: $muted; cursor: pointer; }
.c-pill:hover { border-color: $faint; }
.c-pill.mine { background: $accentsoft; border-color: $accent; color: $accent; }
.c-pillic { font-size: 16px; line-height: 1; margin-right: 5px; }
.c-threadlink { display: flex; flex-direction: row; align-items: center; margin: 4px 0px 2px 0px; padding: 4px 10px 4px 6px; border-radius: 8px;
  background: $field; font-size: 0.8125rem; cursor: pointer; }
.c-threadlink:hover { background: $picked; }
.c-threadcount { font-weight: 700; color: $accent; margin: 0px 8px 0px 4px; }
.c-threadlast { color: $faint; }
.c-threadlink .c-facebox { margin-right: 3px; }
.c-card { display: flex; flex-direction: row; align-items: center; max-width: 100%; margin: 4px 0px 2px 0px; padding: 10px 12px; border-radius: 9px;
  background: $field; border: 1px solid $line; cursor: pointer; }
.c-card .c-ic { font-size: 28px; color: $accent; margin-right: 10px; }
.c-cardname { font-weight: 600; color: $accent; overflow-wrap: anywhere; }
.c-cardinfo { font-size: 0.75rem; color: $faint; }
.c-pic { border-radius: 10px; margin: 4px 0px 2px 0px; flex-shrink: 0; cursor: pointer; background: $field; }
.c-call { display: flex; flex-direction: row; align-items: center; margin: 4px 0px 2px 0px; padding: 8px 8px 8px 12px; border-radius: 10px;
  background: $field; border: 1px solid $line; }
.c-call .c-ic { color: $green; margin-right: 10px; }
.c-btn { display: flex; max-width: 100%; align-items: center; justify-content: center; min-height: 32px; box-sizing: border-box; padding: 3px 16px; border-radius: 7px; font-size: 0.875rem;
  font-weight: 600; cursor: pointer; background: $picked; color: $strong; flex-shrink: 0; }
.c-btn:hover { opacity: 0.88; }
.c-btn.go { background: $accent; color: #ffffff; }
.c-btn.join { background: $green; color: #ffffff; }
.c-btn.stop { background: $red; color: #ffffff; }
.c-btn.low { min-height: 28px; padding: 3px 12px; }
.c-voice { display: flex; flex-direction: row; align-items: center; min-height: 48px; margin: 4px 0px 2px 0px; padding: 0px 16px 0px 8px; border-radius: 24px;
  background: $accent; color: #ffffff; max-width: 100%; }
.c-play { display: flex; align-items: center; justify-content: center; width: 32px; height: 32px; border-radius: 50%; background: #ffffff;
  cursor: pointer; flex-shrink: 0; margin-right: 12px; }
.c-play .c-ic { color: $accent; font-size: 22px; }
.c-wave { display: flex; flex-direction: row; align-items: center; height: 32px; cursor: pointer; }
.c-peak { width: 3px; margin-right: 2px; border-radius: 2px; background: #ffffff; opacity: 0.5; flex-shrink: 0; }
.c-peak.past { opacity: 1; }
.c-long { font-size: 0.8125rem; font-weight: 600; margin-left: 12px; flex-shrink: 0; }

.c-pillbar { display: flex; flex-direction: row; justify-content: center; position: absolute; left: 0px; right: 0px; }
.c-latest { display: flex; flex-direction: row; align-items: center; min-height: 34px; padding: 0px 14px 0px 10px; border-radius: 17px; background: $raised;
  border: 1px solid $line; box-shadow: 0px 2px 10px $shadow; color: $strong; font-size: 0.8125rem; font-weight: 600; cursor: pointer; }
.c-latest .c-ic { color: $strong; margin-right: 6px; }
.c-since { display: flex; flex-direction: row; align-items: center; position: absolute; left: 16px; right: 24px; top: 0px; min-height: 28px; padding: 0px 12px;
  border-radius: 0px 0px 9px 9px; background: $accent; color: #ffffff; font-size: 0.8125rem; font-weight: 600; box-shadow: 0px 2px 8px $shadow; }
.c-sincego { cursor: pointer; }

.c-foot { display: flex; flex-direction: column; flex-shrink: 0; padding: 0px 16px 0px 16px; min-width: 0px; }
.c-write { display: flex; flex-direction: row; align-items: flex-end; min-height: 46px; padding: 0px 8px; border-radius: 10px; background: $field; min-width: 0px; }
.c-write .c-ib { margin-bottom: 7px; }
.c-write.under { border-radius: 0px 0px 10px 10px; }
.c-field { flex-grow: 1; flex-shrink: 1; min-width: 0px; }
.c-about { display: flex; flex-direction: row; align-items: center; min-height: 32px; padding: 0px 6px 0px 14px; border-radius: 10px 10px 0px 0px;
  background: $picked; font-size: 0.8125rem; color: $muted; }
.c-about .c-ic { font-size: 18px; }
.c-aboutname { font-weight: 700; color: $strong; margin-left: 4px; }
.c-typing { display: flex; flex-direction: row; align-items: center; min-height: 24px; padding: 0px 4px; font-size: 0.75rem; color: $muted; flex-shrink: 0; }
.c-typing .c-ic { font-size: 18px; margin-right: 4px; }
.c-typing b { color: $strong; }
.c-names { display: flex; flex-direction: column; margin-bottom: 6px; padding: 6px; border-radius: 10px; background: $raised; border: 1px solid $line;
  box-shadow: 0px 2px 12px $shadow; }
.c-namesrow { display: flex; flex-direction: row; align-items: center; min-height: 34px; padding: 0px 8px; border-radius: 6px; cursor: pointer; font-weight: 500; }
.c-namesrow:hover { background: $picked; }
.c-namesrow.on { background: $picked; }
.c-namesrow .c-facebox { margin-right: 10px; }
.c-rec { display: flex; flex-direction: row; align-items: center; flex-grow: 1; flex-shrink: 1; min-width: 0px; height: 46px; }
.c-recdot { width: 10px; height: 10px; border-radius: 50%; background: $red; margin: 0px 10px 0px 8px; flex-shrink: 0; }
.c-recwave { display: flex; flex-direction: row; align-items: center; justify-content: flex-end; flex-grow: 1; flex-shrink: 1; flex-basis: 0px; height: 32px; overflow: hidden; margin: 0px 12px; min-width: 0px; }
.c-recwave .c-peak { background: $accent; opacity: 1; }
.c-notice { display: flex; flex-direction: row; align-items: center; margin: 0px 0px 6px 0px; padding: 7px 8px 7px 12px; border-radius: 9px; font-size: 0.8125rem;
  background: $accentsoft; color: $strong; }

.c-pane { display: flex; flex-direction: column; width: 244px; flex-shrink: 0; min-height: 0px; background: $pane; border-left: 1px solid $line; }
.c-pane.wide { width: 380px; background: $main; }
.c-panehead { display: flex; flex-direction: row; align-items: center; min-height: 44px; flex-shrink: 0; padding: 0px 8px 0px 16px; font-weight: 700; color: $strong;
  border-bottom: 1px solid $line; }
.c-panelist { display: flex; flex-direction: column; flex-grow: 1; min-height: 0px; overflow-y: auto; padding: 8px 8px 12px 8px;
  scrollbar-width: thin; scrollbar-color: $picked transparent; -azul-scrollbar-button: transparent; }
.c-panelist.flush { padding: 4px 0px 12px 0px; }
.c-group { padding: 14px 8px 4px 8px; font-size: 0.75rem; font-weight: 600; color: $muted; flex-shrink: 0; }
.c-person { display: flex; flex-direction: row; align-items: center; min-height: 42px; padding: 0px 8px; border-radius: 7px; flex-shrink: 0; cursor: pointer; }
.c-person:hover { background: $picked; }
.c-person.away { opacity: 0.65; }
.c-person .c-facebox { margin-right: 11px; }
.c-personname { font-weight: 500; }
.c-hit { display: flex; flex-direction: row; align-items: flex-start; margin: 0px 8px 6px 8px; padding: 8px 10px; border-radius: 8px; background: $field; flex-shrink: 0;
  cursor: pointer; min-width: 0px; }
.c-hit:hover { background: $picked; }
.c-hit .c-facebox { margin-right: 10px; }
.c-empty { display: flex; flex-direction: column; align-items: center; justify-content: center; flex-grow: 1; padding: 24px; text-align: center; color: $muted; }
.c-emptyic { font-size: 44px; line-height: 1; color: $faint; margin-bottom: 10px; }
.c-emptyname { font-size: 1.125rem; font-weight: 700; color: $strong; margin-bottom: 14px; max-width: 100%; }
.c-start { display: flex; flex-direction: column; align-items: flex-start; padding: 28px 20px 10px 16px; flex-shrink: 0; }
.c-startic { display: flex; align-items: center; justify-content: center; width: 60px; height: 60px; border-radius: 50%; background: $field; margin-bottom: 10px; }
.c-startic .c-ic { font-size: 34px; color: $strong; }
.c-startname { font-size: 1.5rem; font-weight: 700; color: $strong; }
.c-ask { display: flex; flex-direction: column; padding: 12px 16px; margin: 12px 16px 4px 16px; border-radius: 10px; background: $field; flex-shrink: 0; }
.c-asktitle { font-weight: 700; color: $strong; margin-bottom: 8px; }
.c-buttons { display: flex; flex-direction: row; flex-wrap: wrap; }
.c-empty .c-buttons { justify-content: center; }
.c-buttons .c-btn { margin: 0px 8px 4px 0px; }

.c-page { display: flex; flex-direction: column; flex-grow: 1; min-height: 0px; min-width: 0px; overflow-y: auto; padding: 16px 24px 24px 24px;
  scrollbar-width: thin; scrollbar-color: $faint transparent; -azul-scrollbar-button: transparent; }
.c-pageform { display: flex; flex-direction: column; width: 100%; max-width: 620px; }

.c-over { position: absolute; left: 0px; top: 0px; width: 100%; height: 100%; }
.c-over.dim { background: $scrim; }
.c-box { display: flex; flex-direction: column; position: absolute; padding: 6px; border-radius: 10px; background: $raised; border: 1px solid $line;
  box-shadow: 0px 6px 24px $shadow; }
.c-item { display: flex; flex-direction: row; align-items: center; color: $ink; min-height: 34px; box-sizing: border-box; padding: 3px 10px; border-radius: 6px; cursor: pointer; font-size: 0.875rem; flex-shrink: 0; }
.c-item:hover { background: $picked; color: $strong; }
.c-item .c-ic { font-size: 18px; margin-right: 10px; }
.c-item.red { color: $red; }
.c-item.red .c-ic { color: $red; }
.c-itemline { height: 1px; background: $line; margin: 5px 6px; flex-shrink: 0; }
.c-moods { display: flex; flex-direction: row; flex-wrap: wrap; }
.c-moodpick { display: flex; align-items: center; justify-content: center; width: 38px; height: 38px; border-radius: 8px; cursor: pointer; }
.c-moodpick:hover { background: $picked; }
.c-moodpick .c-mood { font-size: 24px; }
.c-dialog { display: flex; flex-direction: column; position: absolute; border-radius: 14px; background: $raised; border: 1px solid $line; box-shadow: 0px 12px 48px $shadow; }
.c-dialoghead { display: flex; flex-direction: row; align-items: center; padding: 16px 12px 4px 20px; font-size: 1.125rem; font-weight: 700; color: $strong; flex-shrink: 0; }
.c-dialogbody { display: flex; flex-direction: column; flex-shrink: 1; overflow-y: auto; scrollbar-width: thin; padding: 8px 20px 20px 20px; min-height: 0px; }
.c-dialogbody > * { flex-shrink: 0; }
.c-label { font-size: 0.75rem; font-weight: 700; color: $muted; margin: 10px 0px 6px 0px; }
.c-input { display: flex; flex-direction: row; align-items: center; min-height: 40px; padding: 0px 10px; border-radius: 8px; background: $column; }
.c-picklist { display: flex; flex-direction: column; min-height: 0px; max-height: 260px; overflow-y: auto; margin-top: 8px;
  scrollbar-width: thin; scrollbar-color: $faint transparent; -azul-scrollbar-button: transparent; }
.c-answers { display: flex; flex-direction: row; flex-wrap: wrap; justify-content: flex-end; margin-top: 12px; }
.c-answers .c-btn { margin: 6px 0px 0px 8px; }
.c-kinds { display: flex; flex-direction: row; padding: 3px; border-radius: 9px; background: $column; margin-top: 4px; }
.c-kind { display: flex; align-items: center; justify-content: center; flex-grow: 1; min-height: 32px; border-radius: 7px; cursor: pointer; font-size: 0.875rem; font-weight: 600;
  color: $muted; }
.c-kind.on { background: $picked; color: $strong; }
.c-warn { color: $red; font-size: 0.8125rem; margin-top: 10px; }
.c-find { font-size: 1.125rem; }

.p-root .c-ib { width: 40px; height: 40px; }
.p-root .c-list { scrollbar-width: none; }
.p-root .c-chans { scrollbar-width: none; }
.p-root .c-panelist { scrollbar-width: none; }
.p-root .c-ic { font-size: 23px; }
.p-root .c-head { min-height: 52px; padding: 0px 6px; }
.p-root .c-foot { padding: 0px 8px; }
.p-root .c-write .c-ib { margin-bottom: 3px; width: 38px; }
.p-root .c-msg { padding-left: 12px; padding-right: 12px; }
.p-root .c-msg.me { padding-left: 9px; }
.p-root .c-msg:hover { background: $main; }
.p-root .c-row { min-height: 44px; }
.p-root .c-row .c-mark { top: 18px; }
.p-root .c-sub { min-height: 36px; }
.p-root .c-elbow { height: 18px; margin-top: -18px; }
.p-root .c-elbow.more { height: 36px; margin-top: -36px; }
.p-root .c-item { min-height: 48px; font-size: 1rem; }
.p-root .c-item .c-ic { font-size: 22px; }
.p-root .c-me { min-height: 60px; }
.p-root .c-person { min-height: 52px; }
.p-drawer { display: flex; flex-direction: row; position: absolute; top: 0px; bottom: 0px; box-shadow: 0px 0px 32px $shadow; }
.p-page { display: flex; flex-direction: column; position: absolute; left: 0px; top: 0px; width: 100%; height: 100%; background: $main; }
.p-sheet { display: flex; flex-direction: column; position: absolute; left: 0px; right: 0px; bottom: 0px; max-height: 88%; overflow-y: auto; box-sizing: border-box;
  scrollbar-width: none; padding: 8px 10px 14px 10px; border-radius: 18px 18px 0px 0px;
  background: $raised; box-shadow: 0px -4px 32px $shadow; }
.p-grip { width: 40px; height: 4px; border-radius: 2px; background: $faint; align-self: center; margin: 2px 0px 8px 0px; flex-shrink: 0; }
";

// ==== Pieces ====

/// A block of `class`.
pub(crate) fn div(class: &str, children: Vec<Dom>) -> Dom {
    let mut dom = Dom::create_div();
    for name in class.split_ascii_whitespace() {
        dom = dom.with_class(name);
    }
    dom.with_children(DomVec::from_vec(children))
}

/// A block of `class` that holds words.
pub(crate) fn words(class: &str, content: impl Into<AzString>) -> Dom {
    div(class, vec![text(content)])
}

/// An icon (a Material name) in the ink of its place.
pub(crate) fn icon(name: &str) -> Dom {
    Dom::create_icon(AzString::from(name)).with_class("c-ic")
}

/// What a tooltip says.
struct Tip(String);

extern "C" fn tip_on(mut data: RefAny, mut info: CallbackInfo) -> Update {
    if let Some(tip) = data.downcast_ref::<Tip>() {
        info.show_tooltip(tip.0.as_str());
    }
    Update::DoNothing
}

extern "C" fn tip_off(_data: RefAny, mut info: CallbackInfo) -> Update {
    info.hide_tooltip();
    Update::DoNothing
}

/// `dom` with a tooltip.
pub(crate) fn tipped(dom: Dom, tip: String) -> Dom {
    let data = RefAny::new(Tip(tip));
    dom.with_callback(EventFilter::Hover(HoverEventFilter::MouseEnter), data.clone(), tip_on)
        .with_callback(EventFilter::Hover(HoverEventFilter::MouseLeave), data, tip_off)
}

/// A button that is an icon: `key` names its words (the tooltip and what a screen reader says), `class` its state (`on`, `red`, `small`).
pub(crate) fn icon_button_with(name: &str, key: &str, class: &str, id: AzString, data: RefAny, callback: azul::callbacks::CallbackType) -> Dom {
    let dom = div(&format!("c-ib {class}"), vec![icon(name)]).with_id(id);
    tipped(clickable_as(dom, key, AccessibilityRole::PushButton, data, callback), t(key))
}

/// [`icon_button_with`] for a command of the window.
pub(crate) fn icon_button(app: &RefAny, name: &str, key: &str, class: &str, id: AzString, action: Action) -> Dom {
    icon_button_with(name, key, class, id, actions::action_ref(app, action), actions::on_action)
}

/// A button with words; `class`: `go`, `join`, `stop`, `low`.
pub(crate) fn button_with(key: &str, class: &str, id: AzString, data: RefAny, callback: azul::callbacks::CallbackType) -> Dom {
    clickable_as(words(&format!("c-btn {class}"), t(key)).with_id(id), key, AccessibilityRole::PushButton, data, callback)
}

/// [`button_with`] for a command of the window.
pub(crate) fn button(app: &RefAny, key: &str, class: &str, id: AzString, action: Action) -> Dom {
    button_with(key, class, id, actions::action_ref(app, action), actions::on_action)
}

/// A person's face: their picture, or their initials on their colour. `size` in px.
pub(crate) fn face(picture: Option<&ImageRef>, name: &str, device: &str, size: u32) -> Dom {
    let font = f64::from(size) * 0.4 / 16.0;
    let css = format!("width: {size}px; height: {size}px; font-size: {font:.3}rem;");
    match picture {
        Some(image) => {
            let said = AccessibilityInfo::named(name, AccessibilityRole::Graphic);
            div("c-face", vec![Dom::create_image(image.clone()).with_class("c-faceimg").with_accessibility_info(said)])
        }
        None => words(&format!("c-face c-bg{}", tone_of(device)), nav::initials(name)),
    }
    .with_css(css)
}

/// A face with the dot of the person's presence. `pane`: it stands on the people's pane.
pub(crate) fn face_with_dot(face: Dom, online: bool, pane: bool) -> Dom {
    let dot = div(&format!("c-dot{}{}", if online { " on" } else { "" }, if pane { " pane" } else { "" }), Vec::new());
    div("c-facebox", vec![face, dot])
}

/// An unread count, `99+` past 99; nothing for none.
pub(crate) fn count(n: usize) -> Option<Dom> {
    (n > 0).then(|| words("c-count", if n > 99 { String::from("99+") } else { n.to_string() }))
}

/// The initials of a team (two letters at most) on its colour, `class` its box. The colour is its name's: the same for everybody in it.
pub(crate) fn team_face(name: &str, class: &str) -> Dom {
    words(&format!("{class} c-bg{}", tone_of(name)), nav::initials(name))
}

#[cfg(test)]
#[path = "look_test.rs"]
mod look_test;
