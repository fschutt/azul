//! AzCtl's look, one inline style per part, each carrying all four looks in ONE string
//! ([`themed!`], azul-drive's pattern): flat by day, flat at night (`@media
//! (prefers-color-scheme: dark)`), flora by day and flora at night (`@theme(flora)`). AzCtl pins
//! flora (`kit::pin_theme`); a `--theme flat` run still gets a whole look.
//!
//! FLORA: the sidebar rests on the strip tone falling to the desk, a page is linen with its
//! hairline rasters, a card a leaf of field paper in a thin rule with a soft cast; the current
//! page's row is the accent stone (`--az-accent`, the Slate family: an operator's tool) under
//! paper ink. FLAT: Office 2010's silver-blue - the navigation pane's gradient, a white leaf on
//! the silver page, the two-stop blue selection.

/// One part's look: `base` (every theme), then `flat` by day, `flat_dark`, `flora` by day and
/// `flora_dark`; state blocks (`:hover { .. }`) may nest in each.
macro_rules! themed {
    ($base:literal, $flat:literal, $flat_dark:literal, $flora:literal, $flora_dark:literal $(,)?) => {
        concat!(
            $base,
            " ",
            $flat,
            " @media (prefers-color-scheme: dark) { ",
            $flat_dark,
            " } @theme(flora) { ",
            $flora,
            " @media (prefers-color-scheme: dark) { ",
            $flora_dark,
            " } }"
        )
    };
}

/// One line of text cut with an ellipsis.
pub const CLIP: &str =
    "min-width: 0px; overflow: hidden; white-space: nowrap; text-overflow: ellipsis;";

// ==== the sidebar ====

/// The sidebar's column.
pub const SIDEBAR: &str = themed!(
    "display: flex; flex-direction: column; flex-grow: 1; width: 100%; height: 100%; \
     min-width: 0px; min-height: 0px; overflow: hidden; font-size: 13px;",
    "background: linear-gradient(to bottom, #EAEFF5, #D6DEE8); color: #1E1E1E;",
    "background: linear-gradient(to bottom, #303338, #25272B); color: #F2F2F2;",
    "background: linear-gradient(to bottom, #EEECE7, #DCD9D2); color: #262521;",
    "background: linear-gradient(to bottom, #282828, #1B1B1B); color: #E7E7E7;",
);

/// The sidebar's top strip: the window's title bar on the sidebar's side (the window is
/// `NoTitle`). It is as tall as the system's title bar and keeps the room of the window's own
/// controls at its left (the traffic lights on macOS), so the environment's switch sits beside
/// them; the strip moves the window, the switch keeps its clicks ([`NO_DRAG`]). `insets` is
/// appkit's reading of the engine's title-bar metrics.
#[must_use]
pub fn title_strip(insets: azul_appkit::ui::TitleInsets) -> String {
    format!(
        "gap: 6px; flex-shrink: 0; min-height: {}px; padding: 0px 12px 0px {}px; \
         -azul-app-region: drag;",
        insets.height,
        insets.left.max(12.0)
    )
}

/// A control inside a window-drag region keeps its clicks.
pub const NO_DRAG: &str = "-azul-app-region: no-drag;";

/// The sidebar's head: the local environment's light under the title strip.
pub const SIDEBAR_HEAD: &str = themed!(
    "display: flex; flex-direction: column; flex-shrink: 0; padding: 0px 12px 8px 12px; \
     font-size: 11px;",
    "border-bottom: 1px solid #C2C9D2; color: #4C607A;",
    "border-bottom: 1px solid #575757; color: #B0B8C4;",
    "border-bottom: 1px solid #C6C3BB; color: #66645C;",
    "border-bottom: 1px solid #3F3F3F; color: #A8A8A8;",
);

/// The rows' column.
pub const SIDEBAR_LIST: &str =
    "display: flex; flex-direction: column; flex-grow: 1; min-height: 0px; overflow-y: auto; \
     padding: 6px 0px 10px 0px;";

/// A page's row.
pub const NAV_ROW: &str = themed!(
    "display: flex; flex-direction: row; align-items: center; height: 28px; flex-shrink: 0; \
     margin: 0px 6px 1px 6px; padding: 0px 8px; border-radius: 5px; cursor: pointer;",
    ":hover { background: #F2F5F9; } :focus { box-shadow: inset 0px 0px 0px 2px #4286F4; }",
    ":hover { background: #3A3D43; } :focus { box-shadow: inset 0px 0px 0px 2px #4683D6; }",
    ":hover { background: #F6F5F1; } :focus { box-shadow: inset 0px 0px 0px 2px #8AA0B0; }",
    ":hover { background: #323232; } :focus { box-shadow: inset 0px 0px 0px 2px #8AA0B0; }",
);

/// The current page's row (after [`NAV_ROW`]).
pub const NAV_ROW_CURRENT: &str = themed!(
    "font-weight: 600;",
    "color: #1E1E1E; background: linear-gradient(to bottom, #DDEBFD, #C1DCFC); \
     box-shadow: inset 0px 0px 0px 1px #84ACDD; :hover { background: #CFE3FC; }",
    "color: #FFFFFF; background: linear-gradient(to bottom, #37577F, #2E4A6E); \
     box-shadow: inset 0px 0px 0px 1px #4A78B0; :hover { background: #335277; }",
    "color: var(--az-on-accent, #F4F2EA); background: var(--az-accent, #4A5C6B); \
     box-shadow: inset 0px 1px 0px rgba(255, 255, 255, 0.16), 0px 1px 2px rgba(48, 45, 38, 0.30); \
     :hover { background: var(--az-accent, #4A5C6B); }",
    "box-shadow: inset 0px 1px 0px rgba(255, 255, 255, 0.10), 0px 1px 3px rgba(0, 0, 0, 0.60);",
);

/// The sub-pages under their page's row (every page's, always shown: the sidebar never moves
/// when another page is picked).
pub const NAV_SUBLIST: &str =
    "display: flex; flex-direction: column; flex-shrink: 0; padding: 0px 0px 3px 0px;";

/// A sub-page's row: indented under its page, a step smaller.
pub const NAV_SUBROW: &str = themed!(
    "display: flex; flex-direction: row; align-items: center; height: 24px; flex-shrink: 0; \
     margin: 0px 6px 1px 34px; padding: 0px 8px; border-radius: 4px; font-size: 12px; \
     cursor: pointer;",
    ":hover { background: #F2F5F9; } :focus { box-shadow: inset 0px 0px 0px 2px #4286F4; }",
    ":hover { background: #3A3D43; } :focus { box-shadow: inset 0px 0px 0px 2px #4683D6; }",
    ":hover { background: #F6F5F1; } :focus { box-shadow: inset 0px 0px 0px 2px #8AA0B0; }",
    ":hover { background: #323232; } :focus { box-shadow: inset 0px 0px 0px 2px #8AA0B0; }",
);

/// The shown sub-page's row (after [`NAV_SUBROW`]).
pub const NAV_SUBROW_CURRENT: &str = themed!(
    "font-weight: 600;",
    "background: #DDEBFD; :hover { background: #DDEBFD; }",
    "background: #2E4A6E; :hover { background: #2E4A6E; }",
    "background: var(--az-accent-soft, #DEE3E7); :hover { background: var(--az-accent-soft, #DEE3E7); }",
    "background: var(--az-accent-soft, #2B3640); :hover { background: var(--az-accent-soft, #2B3640); }",
);

/// A row's icon.
pub const NAV_ICON: &str = "font-size: 17px; width: 20px; flex-shrink: 0; margin-right: 8px;";

/// A group's heading in the sidebar ("Infrastructure"): small capitals over its rows.
pub const NAV_GROUP: &str = "font-size: 10px; letter-spacing: 1px; text-transform: uppercase; \
     opacity: 0.65; padding: 12px 14px 3px 14px; flex-shrink: 0;";

/// The room before the last group (Setup, Settings, Help), which has no heading.
pub const NAV_GROUP_GAP: &str = "height: 14px; flex-shrink: 0;";

/// A row's label.
pub const NAV_LABEL: &str =
    "flex-grow: 1; min-width: 0px; overflow: hidden; white-space: nowrap; text-overflow: ellipsis;";

/// A count on a row (open reports, open pages, running jobs): a pill.
pub const PILL: &str = themed!(
    "flex-shrink: 0; margin-left: 4px; padding: 0px 6px; border-radius: 8px; font-size: 10px; \
     font-weight: 700; line-height: 15px;",
    "color: #FFFFFF; background: #8A9BB3;",
    "background: #56657A;",
    "color: #FBFAF6; background: #9C9890;",
    "color: #E7E7E7; background: #4A4A4A;",
);

/// A pill that wants attention (an error, LIVE).
pub const PILL_ALERT: &str = themed!(
    "flex-shrink: 0; margin-left: 4px; padding: 0px 6px; border-radius: 8px; font-size: 10px; \
     font-weight: 700; line-height: 15px;",
    "color: #FFFFFF; background: system:danger;",
    "color: #FFFFFF; background: #C0392B;",
    "color: #FBFAF6; background: #A33A2E;",
    "color: #FBFAF6; background: #B24A3D;",
);

/// The local environment's status light in the sidebar's head.
pub const LIGHT: &str = themed!(
    "display: flex; flex-direction: column; flex-shrink: 0; margin-top: 4px; padding: 6px 8px; \
     border-radius: 5px; font-size: 12px;",
    "background: #F2F5F9; border: 1px solid #C2C9D2;",
    "background: #2B2E33; border: 1px solid #4A4D52;",
    "background: #F6F5F1; border: 1px solid #C6C3BB;",
    "background: #222222; border: 1px solid #3F3F3F;",
);

/// The light's row: the dot and its words (a click opens the Local environment page).
pub const LIGHT_ROW: &str = themed!(
    "gap: 6px; cursor: pointer; border-radius: 4px;",
    ":focus { box-shadow: inset 0px 0px 0px 2px #4286F4; }",
    ":focus { box-shadow: inset 0px 0px 0px 2px #4683D6; }",
    ":focus { box-shadow: inset 0px 0px 0px 2px #8AA0B0; }",
    ":focus { box-shadow: inset 0px 0px 0px 2px #8AA0B0; }",
);

/// The light's dot (after a tone).
pub const LED: &str =
    "width: 10px; height: 10px; border-radius: 5px; flex-shrink: 0; padding: 0px;";

/// The light's caption ("Local environment").
pub const LIGHT_CAPTION: &str = "font-size: 10px; letter-spacing: 1px; text-transform: uppercase;";

/// The light's few words ("Running, 3 of 3 nodes"); they wrap rather than lose their end.
pub const LIGHT_TEXT: &str = "font-weight: 600; overflow-wrap: anywhere;";

/// Why the light is amber or red.
pub const LIGHT_DETAIL: &str = "font-size: 11px; padding-top: 2px; overflow-wrap: anywhere;";

// ==== the page ====

/// The page the cards lie on: Office's silver, flora's linen; it scrolls.
pub const PAGE: &str = themed!(
    "display: flex; flex-direction: column; flex-grow: 1; width: 100%; height: 100%; \
     min-width: 0px; min-height: 0px; box-sizing: border-box; padding: 12px 16px; \
     overflow-y: auto; font-size: 13px;",
    "background: #DCE2E9; color: #1E1E1E;",
    "background: #191919; color: #F2F2F2;",
    "background: #E6E4DF; background: #E6E4DF, \
     repeating-linear-gradient(0deg, rgba(90, 86, 74, 0.031) 0px, rgba(90, 86, 74, 0.031) 1px, \
     rgba(90, 86, 74, 0) 1px, rgba(90, 86, 74, 0) 3px), \
     repeating-linear-gradient(90deg, rgba(90, 86, 74, 0.022) 0px, rgba(90, 86, 74, 0.022) 1px, \
     rgba(90, 86, 74, 0) 1px, rgba(90, 86, 74, 0) 3px); color: #262521;",
    "background: #151515; color: #E7E7E7;",
);

/// The page's head: its title, when the data came, its buttons.
pub const PAGE_HEAD: &str =
    "display: flex; flex-direction: row; align-items: center; flex-shrink: 0; \
     padding: 0px 0px 10px 0px; flex-wrap: wrap;";

/// The page's title.
pub const PAGE_TITLE: &str = themed!(
    "font-size: 20px; font-weight: 600; margin: 0px 12px 0px 0px;",
    "color: #1E3287;",
    "color: #DCE3F2;",
    "font-family: EB Garamond, Georgia, Times New Roman, serif; font-weight: 700; \
     color: #262521;",
    "font-family: EB Garamond, Georgia, Times New Roman, serif; font-weight: 700; \
     color: #E7E7E7;",
);

/// A node with a tooltip: the OS tooltip window opens under it on hover.
pub const TIP_WRAP: &str = "display: inline-flex; flex-shrink: 0; align-items: center;";

/// The (i) icon at a card head's far edge or beside a control: its tooltip explains the thing.
pub const INFO: &str = themed!(
    "font-size: 15px; flex-shrink: 0; margin: 0px 2px 0px 8px; cursor: help;",
    "color: #5A6878;",
    "color: #9AA6B5;",
    "color: #66645C;",
    "color: #A8A8A8;",
);

/// The sub-page's name after the page's title.
pub const PAGE_SUBTITLE: &str = themed!(
    "font-size: 16px; margin: 0px 12px 0px 0px;",
    "color: #5A6878;",
    "color: #9AA6B5;",
    "color: #66645C;",
    "color: #A8A8A8;",
);

/// Secondary text: when the data came, a caption.
pub const QUIET: &str = themed!(
    "font-size: 12px;",
    "color: #5A6878;",
    "color: #9AA6B5;",
    "color: #66645C;",
    "color: #A8A8A8;",
);

/// A card: a leaf of paper in a thin rule with a soft cast.
pub const CARD: &str = themed!(
    "display: flex; flex-direction: column; flex-shrink: 0; min-width: 0px; \
     margin: 0px 0px 12px 0px; border-radius: 3px; overflow: hidden;",
    "background: #FFFFFF; border: 1px solid #B8C2CE; \
     box-shadow: 0px 1px 3px rgba(40, 60, 90, 0.14);",
    "background: #262626; border: 1px solid #4A4A4A; box-shadow: 0px 1px 3px rgba(0, 0, 0, 0.50);",
    "background: #FBFAF6; border: 1px solid #C6C3BB; border-radius: 5px; \
     box-shadow: 0px 1px 2px rgba(48, 45, 38, 0.14), 0px 4px 12px rgba(48, 45, 38, 0.12);",
    "background: #1D1D1D; border: 1px solid #3F3F3F; \
     box-shadow: 0px 1px 2px rgba(0, 0, 0, 0.55), 0px 4px 12px rgba(0, 0, 0, 0.45);",
);

/// A card's title band.
pub const CARD_HEAD: &str = themed!(
    "display: flex; flex-direction: row; align-items: center; flex-shrink: 0; \
     padding: 6px 12px; font-size: 12px; font-weight: 700;",
    "background: linear-gradient(to bottom, #FFFFFF, #EDF1F5); border-bottom: 1px solid #C2C9D2; \
     color: #4C607A;",
    "background: linear-gradient(to bottom, #474747, #3A3A3A); border-bottom: 1px solid #1E1E1E; \
     color: #D0D0D0;",
    "background: linear-gradient(to bottom, #FAF9F5, #ECEAE4); border-bottom: 1px solid #C6C3BB; \
     color: #4E4C45; font-family: EB Garamond, Georgia, Times New Roman, serif; \
     text-transform: uppercase; letter-spacing: 1px;",
    "background: linear-gradient(to bottom, #333333, #292929); border-bottom: 1px solid #101010; \
     color: #BCBCBC; font-family: EB Garamond, Georgia, Times New Roman, serif; \
     text-transform: uppercase; letter-spacing: 1px;",
);

/// A card's body.
pub const CARD_BODY: &str =
    "display: flex; flex-direction: column; padding: 10px 12px; min-width: 0px;";

/// Cards side by side, wrapping.
pub const CARD_ROW: &str =
    "display: flex; flex-direction: row; flex-wrap: wrap; align-items: flex-start; \
     flex-shrink: 0; gap: 12px;";

/// A card in a [`CARD_ROW`]: a share of the row.
pub const CARD_TILE: &str = "flex-grow: 1; flex-basis: 260px; min-width: 220px;";

/// A label and its value.
pub const FACT_ROW: &str =
    "display: flex; flex-direction: row; align-items: baseline; padding: 2px 0px; \
     min-width: 0px;";

/// A fact's label.
pub const FACT_LABEL: &str = themed!(
    "width: 160px; flex-shrink: 0; padding-right: 8px; font-size: 12px;",
    "color: #5A6878;",
    "color: #9AA6B5;",
    "color: #66645C;",
    "color: #A8A8A8;",
);

/// A fact's value.
pub const FACT_VALUE: &str =
    "flex-grow: 1; min-width: 0px; font-size: 13px; overflow-wrap: anywhere;";

/// A big number of a card (a count).
pub const BIG: &str = "font-size: 26px; font-weight: 600; line-height: 32px;";

// ==== tables ====

/// A simple table's frame.
pub const TABLE: &str = "display: flex; flex-direction: column; min-width: 0px; flex-shrink: 0;";

/// The header row.
pub const TABLE_HEAD: &str = themed!(
    "display: flex; flex-direction: row; flex-shrink: 0; min-height: 24px; align-items: center; \
     font-size: 12px; font-weight: 600;",
    "background: linear-gradient(to bottom, #FFFFFF, #EDF1F5); border-bottom: 1px solid #C2C9D2; \
     color: #4C607A;",
    "background: linear-gradient(to bottom, #474747, #3A3A3A); border-bottom: 1px solid #1E1E1E; \
     color: #D0D0D0;",
    "background: linear-gradient(to bottom, #FAF9F5, #ECEAE4); border-bottom: 1px solid #C6C3BB; \
     color: #4E4C45;",
    "background: linear-gradient(to bottom, #333333, #292929); border-bottom: 1px solid #101010; \
     color: #BCBCBC;",
);

/// A row.
pub const TABLE_ROW: &str = themed!(
    "display: flex; flex-direction: row; flex-shrink: 0; min-height: 24px; align-items: center; \
     font-size: 12px;",
    "border-bottom: 1px solid #E4E8ED;",
    "border-bottom: 1px solid #333333;",
    "border-bottom: 1px solid #E6E3DC;",
    "border-bottom: 1px solid #2C2C2C;",
);

/// A row a click acts on (after [`TABLE_ROW`]).
pub const TABLE_ROW_PICK: &str = themed!(
    "cursor: pointer;",
    ":hover { background: #E3F1FB; } :focus { box-shadow: inset 0px 0px 0px 2px #4286F4; }",
    ":hover { background: #3A3D43; } :focus { box-shadow: inset 0px 0px 0px 2px #4683D6; }",
    ":hover { background: #F2F0EA; } :focus { box-shadow: inset 0px 0px 0px 2px #8AA0B0; }",
    ":hover { background: #2A2A2A; } :focus { box-shadow: inset 0px 0px 0px 2px #8AA0B0; }",
);

/// The picked row (after [`TABLE_ROW`]).
pub const TABLE_ROW_PICKED: &str = themed!(
    "",
    "background: #DDEBFD; :hover { background: #DDEBFD; }",
    "background: #2E4A6E; :hover { background: #2E4A6E; }",
    "background: var(--az-accent-soft, #DEE3E7); :hover { background: var(--az-accent-soft, #DEE3E7); }",
    "background: var(--az-accent-soft, #2B3640); :hover { background: var(--az-accent-soft, #2B3640); }",
);

/// A cell (its width is the caller's).
pub const CELL: &str =
    "padding: 3px 6px; box-sizing: border-box; min-width: 0px; overflow: hidden; \
     white-space: nowrap; text-overflow: ellipsis; flex-shrink: 0;";

/// A cell that may wrap (a message, a reason).
pub const CELL_WRAP: &str =
    "padding: 3px 6px; box-sizing: border-box; min-width: 0px; overflow-wrap: anywhere; \
     flex-shrink: 0;";

/// Code, paths, log lines.
pub const MONO: &str =
    "font-family: SF Mono, Menlo, Consolas, DejaVu Sans Mono, monospace; font-size: 12px;";

// ==== badges, banners, meters ====

/// A badge's base: a small rounded label.
pub const BADGE: &str =
    "flex-shrink: 0; padding: 1px 7px; border-radius: 9px; font-size: 11px; font-weight: 700; \
     line-height: 16px; white-space: nowrap;";

/// A finding or a check as a line that wraps, in a tone (after one of the tones below): what
/// azctl said about something, a sentence long.
pub const NOTE: &str =
    "align-self: flex-start; margin: 2px 0px; padding: 2px 8px; border-radius: 4px; \
     font-size: 12px; font-weight: 600; overflow-wrap: anywhere; max-width: 100%;";

/// Good news.
pub const TONE_OK: &str = themed!(
    "",
    "color: #FFFFFF; background: #3A7D44;",
    "color: #FFFFFF; background: #3E8B4A;",
    "color: #FBFAF6; background: #44684F;",
    "color: #FBFAF6; background: #4E7A5B;",
);

/// Something to look at.
pub const TONE_WARN: &str = themed!(
    "",
    "color: #1E1E1E; background: #F2C14E;",
    "color: #1E1E1E; background: #D9A93A;",
    "color: #FBFAF6; background: #8A6A1F;",
    "color: #1B1B1B; background: #C9A24A;",
);

/// Bad news.
pub const TONE_BAD: &str = themed!(
    "",
    "color: #FFFFFF; background: system:danger;",
    "color: #FFFFFF; background: #C0392B;",
    "color: #FBFAF6; background: #A33A2E;",
    "color: #FBFAF6; background: #B24A3D;",
);

/// Neither.
pub const TONE_MUTED: &str = themed!(
    "",
    "color: #FFFFFF; background: #8A9BB3;",
    "color: #E7E7E7; background: #56657A;",
    "color: #FBFAF6; background: #9C9890;",
    "color: #E7E7E7; background: #4A4A4A;",
);

/// A banner: an error, a finding, a result, LIVE.
pub const BANNER: &str =
    "display: flex; flex-direction: column; flex-shrink: 0; margin: 0px 0px 12px 0px; \
     padding: 8px 12px; border-radius: 4px; font-size: 13px;";

/// An error's banner (after [`BANNER`]).
pub const BANNER_BAD: &str = themed!(
    "",
    "background: #FDECEA; border: 1px solid #E6A19B; color: #6B1A14;",
    "background: #3A1F1D; border: 1px solid #7A3A33; color: #F6D3CF;",
    "background: #F6E7E2; border: 1px solid #D4A398; color: #5E2A22;",
    "background: #2E1C19; border: 1px solid #6E3A31; color: #F0D6CF;",
);

/// A finding's banner (after [`BANNER`]).
pub const BANNER_WARN: &str = themed!(
    "",
    "background: #FFF6DB; border: 1px solid #E6C979; color: #5A4300;",
    "background: #3A3220; border: 1px solid #7A6A33; color: #F2E6C2;",
    "background: #F5EEDB; border: 1px solid #D2BF8C; color: #4E3F14;",
    "background: #2E2A1B; border: 1px solid #6E6233; color: #EFE5C6;",
);

/// A result's banner (after [`BANNER`]).
pub const BANNER_OK: &str = themed!(
    "",
    "background: #E8F5EA; border: 1px solid #9CCBA3; color: #1C4A24;",
    "background: #1E3322; border: 1px solid #3F6E47; color: #D3EDD7;",
    "background: #E6ECE4; border: 1px solid #A9BDA9; color: #24402C;",
    "background: #1C2A1F; border: 1px solid #3E5C45; color: #D5E6D8;",
);

/// A banner's first line.
pub const BANNER_TITLE: &str = "font-weight: 700; padding-bottom: 2px;";

/// A fill meter's track.
pub const METER: &str = themed!(
    "position: relative; height: 12px; border-radius: 6px; overflow: hidden; flex-shrink: 0; \
     margin: 4px 0px;",
    "background: #E4E8ED; border: 1px solid #C2C9D2;",
    "background: #333333; border: 1px solid #4A4A4A;",
    "background: #ECEAE4; border: 1px solid #C6C3BB;",
    "background: #2A2A2A; border: 1px solid #3F3F3F;",
);

/// A meter's tick at a threshold.
pub const METER_MARK: &str = themed!(
    "position: absolute; top: 0px; bottom: 0px; width: 2px;",
    "background: #1E3287;",
    "background: #DCE3F2;",
    "background: #262521;",
    "background: #E7E7E7;",
);

// ==== forms, progress ====

/// A form's row: its fields side by side.
pub const FORM_ROW: &str =
    "display: flex; flex-direction: row; flex-wrap: wrap; align-items: flex-end; gap: 8px; \
     flex-shrink: 0; padding: 4px 0px;";

/// One item of a [`FORM_ROW`]: a flex box of its own, so a widget's own `align-self` (azul's
/// Button aligns itself at the start) cannot lift it off the row's baseline.
pub const FORM_ITEM: &str = "display: flex; flex-shrink: 0; min-width: 0px;";

/// A field: its label over its input.
pub const FIELD: &str = "display: flex; flex-direction: column; min-width: 0px;";

/// A field's label.
pub const FIELD_LABEL: &str = themed!(
    "font-size: 11px; padding-bottom: 2px;",
    "color: #5A6878;",
    "color: #9AA6B5;",
    "color: #66645C;",
    "color: #A8A8A8;",
);

/// The progress of a long command: its last lines.
pub const PROGRESS: &str = themed!(
    "display: flex; flex-direction: column; flex-shrink: 0; margin: 0px 0px 12px 0px; \
     padding: 8px 12px; border-radius: 4px;",
    "background: #F4F7FA; border: 1px solid #C2C9D2;",
    "background: #222222; border: 1px solid #4A4A4A;",
    "background: #F3F1EB; border: 1px solid #C6C3BB;",
    "background: #1B1B1B; border: 1px solid #3F3F3F;",
);

// The confirm is azul's MessageBox: the widget's own look in the theme AzCtl pins.

/// A node's disks as boxes, wrapping.
pub const DISK_BOXES: &str =
    "display: flex; flex-direction: row; flex-wrap: wrap; align-items: flex-start; min-width: 0px;";

/// A node's name over its boxes.
pub const DISK_NODE: &str = "font-weight: 600; font-size: 13px; padding: 6px 0px 4px 0px;";

/// A disk as a box; its tone's colours follow.
pub const DISK_BOX: &str =
    "display: flex; flex-direction: column; width: 118px; min-height: 58px; margin: 0px 8px 8px 0px; \
     padding: 6px 8px; border-radius: 4px; box-sizing: border-box; cursor: pointer; flex-shrink: 0;";

/// The disk's name in its box.
pub const DISK_BOX_LABEL: &str =
    "font-size: 12px; font-weight: 700; white-space: nowrap; overflow: hidden; text-overflow: ellipsis;";

/// A small line in a box (the state, the bay).
pub const DISK_BOX_SMALL: &str =
    "font-size: 11px; white-space: nowrap; overflow: hidden; text-overflow: ellipsis;";

/// A disk's details in its popover.
pub const DISK_POP: &str =
    "display: flex; flex-direction: column; width: 420px; padding: 10px 12px; font-size: 12px;";

/// The runbook column beside a page.
pub const RUNBOOK_RAIL: &str = themed!(
    "display: flex; flex-direction: column; width: 300px; flex-shrink: 0; min-height: 0px; \
     overflow-y: auto; padding: 12px 12px; box-sizing: border-box; font-size: 13px;",
    "background: #F3F5F8; border-left: 1px solid #C2C9D2; color: #1E1E1E;",
    "background: #2A2C30; border-left: 1px solid #1E1E1E; color: #F2F2F2;",
    "background: #F4F2ED; border-left: 1px solid #C6C3BB; color: #262521;",
    "background: #222222; border-left: 1px solid #101010; color: #E7E7E7;",
);

/// One step of a runbook: the tick, the words, Go.
pub const RUNBOOK_STEP: &str =
    "display: flex; flex-direction: row; align-items: flex-start; gap: 8px; padding: 6px 0px; \
     min-width: 0px;";

/// A step's words.
pub const RUNBOOK_WORDS: &str =
    "flex-grow: 1; min-width: 0px; overflow-wrap: anywhere; line-height: 18px;";

/// A ticked step's words.
pub const RUNBOOK_WORDS_DONE: &str = themed!(
    "flex-grow: 1; min-width: 0px; overflow-wrap: anywhere; line-height: 18px;",
    "color: #7A8794;",
    "color: #8A949F;",
    "color: #8A877E;",
    "color: #8F8F8F;",
);

#[cfg(test)]
#[path = "tests/look_tests.rs"]
mod tests;
