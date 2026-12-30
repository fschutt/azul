//! The recovery kit as a sheet of paper: the text that a person can type in again, and the same as QR codes. Black on white, whatever
//! the window looks like.

use azul::{pdf::Pdf, prelude::*, str::String as AzString};
use azul_appkit::{qr::QrCode, ui::qr_dom};

use crate::l10n::{t, t_args, Arg};
use azctl::api::KitSheet;

/// A4 at 96 dots per inch.
const A4: (f32, f32) = (794.0, 1123.0);
/// The longest row of the text. A longer line of the kit goes on in the next row, and the reader puts it together again.
const ROW_CHARS: usize = 78;
/// How wide one module of a code is. A code of the kit has about a hundred of them, so two stand side by side.
const MODULE_PX: usize = 3;

/// The rows of the text as they stand on the paper.
#[must_use]
pub fn rows(text: &str) -> Vec<&str> {
    let mut rows = Vec::new();
    for line in text.lines() {
        let mut rest = line;
        while let Some((at, _)) = rest.char_indices().nth(ROW_CHARS) {
            // a row ends after a word where it can: a cut word is read again all the same
            let end = rest[..at].rfind(' ').map_or(at, |space| space + 1);
            let (row, next) = rest.split_at(end);
            rows.push(row.trim_end());
            rest = next;
        }
        rows.push(rest);
    }
    rows
}

fn block(text: &str, css: &str) -> Dom {
    Dom::create_div()
        .with_css(css.to_string())
        .with_child(Dom::create_span_with_text(AzString::from(text)))
}

fn sheet_dom(sheet: &KitSheet, codes: &[QrCode]) -> Dom {
    let mut body = Dom::create_body().with_css(
        "margin: 0px; padding: 48px 56px; background: #ffffff; color: #000000; font-family: sans-serif; font-size: 13px; display: flex; \
         flex-direction: column;",
    );
    let title = t_args("azctl-setup-kit-title", &[("cluster", Arg::from(sheet.cluster.as_str()))]);
    body.add_child(block(&title, "font-size: 26px; font-weight: bold;"));
    body.add_child(block(
        &t("azctl-setup-kit-paper-who"),
        "margin-top: 4px; padding-bottom: 10px; border-bottom: 2px solid #000000; font-weight: bold;",
    ));
    body.add_child(block(&t("azctl-setup-kit-paper-use"), "margin-top: 12px;"));
    let mut text = Dom::create_div().with_css(
        "margin-top: 16px; padding: 12px; border: 1px solid #000000; font-family: monospace; font-size: 12px; display: flex; \
         flex-direction: column;",
    );
    for row in rows(sheet.text()) {
        text.add_child(block(row, "margin: 1px 0px;"));
    }
    body.add_child(text);
    let mut side_by_side = Dom::create_div()
        .with_css("margin-top: 16px; display: flex; flex-direction: row; flex-wrap: wrap; justify-content: space-between;");
    for (at, code) in codes.iter().enumerate() {
        let nr = t_args(
            "azctl-setup-kit-paper-code",
            &[("nr", Arg::from(at + 1)), ("of", Arg::from(codes.len()))],
        );
        side_by_side.add_child(
            Dom::create_div()
                .with_css("display: flex; flex-direction: column; margin-bottom: 12px;")
                .with_child(qr_dom(code, MODULE_PX))
                .with_child(block(&nr, "text-align: center;")),
        );
    }
    body.add_child(side_by_side);
    body
}

/// The sheet as a PDF, laid out with the fonts of the window.
///
/// # Errors
/// A code did not fit, or the writer made no file; in the language of the window.
pub fn pdf(info: &mut CallbackInfo, sheet: &KitSheet) -> Result<Vec<u8>, String> {
    let codes = sheet
        .codes()
        .iter()
        .map(|code| QrCode::encode(code.as_bytes()).map_err(|e| e.to_string()))
        .collect::<Result<Vec<_>, _>>()?;
    let made = Pdf::create()
        .from_dom_in_callback(*info, sheet_dom(sheet, &codes), A4.0, A4.1)
        .as_ref()
        .to_vec();
    if made.is_empty() {
        Err(t("azctl-setup-kit-no-pdf"))
    } else {
        Ok(made)
    }
}

/// The name that the save dialog proposes: `azlin-recovery-kit-eu1.pdf`.
#[must_use]
pub fn file_name(sheet: &KitSheet) -> String {
    format!("azlin-recovery-kit-{}.pdf", sheet.cluster)
}

#[cfg(test)]
#[path = "../tests/setup_kit_sheet_tests.rs"]
pub(super) mod tests;
