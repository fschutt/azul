//! The scenes of "Advanced" of a domain at Cloudflare: closed, a token that is checked, the saved token with the records, and the sheets
//! of one record. The account is the sample one (`ws_fakes`): no token of it is real and nothing leaves this computer.

use azworkspace_core::{admin_model, cf_records::RecordKind, connect::zone_token_entry};

use crate::{
    ws::{Field, Ws},
    ws_actions::Act,
    ws_e2e::{discover_all, press, reset},
    ws_fakes::{CASE_CONNECT, SAMPLE_CF_TOKEN},
    ws_nav::Section,
    ws_zone::{Records, ZoneAct, ZoneField, ZoneSheet},
};

/// The scenes of this file.
pub(crate) const SCENES: [&str; 7] = ["zone-closed", "zone-token", "zone-checked", "zone-records", "sheet-zone-add", "sheet-zone-edit", "sheet-zone-delete"];

/// Whether `name` is one of them.
pub(crate) fn is_scene(name: &str) -> bool {
    SCENES.contains(&name)
}

fn act(a: ZoneAct) -> Act {
    Act::Zone(a)
}

/// The page of the domain, with no token saved.
fn page(ws: &mut Ws) {
    reset(ws, admin_model::sample());
    discover_all(ws);
    ws.zone_ui.forget();
    // the keyring of a sample run is a list in memory
    let _none = ws.services.keyring.delete(&zone_token_entry(CASE_CONNECT));
    ws.open_section(Section::Domains);
    ws.tab = 1;
    ws.domain_open = Some(CASE_CONNECT.to_string());
}

fn saved(ws: &mut Ws) {
    press(ws, act(ZoneAct::Toggle(CASE_CONNECT.to_string())));
    ws.keep_draft(&Field::Zone(ZoneField::Token), SAMPLE_CF_TOKEN);
    press(ws, act(ZoneAct::Check));
    press(ws, act(ZoneAct::Save));
}

fn add_one(ws: &mut Ws) {
    press(ws, act(ZoneAct::Sheet(ZoneSheet::Add)));
    ws.keep_draft(&Field::Zone(ZoneField::Name), "wp");
    press(ws, act(ZoneAct::Kind(RecordKind::A)));
    ws.keep_draft(&Field::Zone(ZoneField::Value), "203.0.113.10");
}

/// Shows the scene `name`.
///
/// # Errors
///
/// The sample account has no record to show.
pub(crate) fn scene(ws: &mut Ws, name: &str) -> Result<(), String> {
    page(ws);
    match name {
        "zone-closed" => {}
        "zone-token" => press(ws, act(ZoneAct::Toggle(CASE_CONNECT.to_string()))),
        "zone-checked" => {
            press(ws, act(ZoneAct::Toggle(CASE_CONNECT.to_string())));
            ws.keep_draft(&Field::Zone(ZoneField::Token), SAMPLE_CF_TOKEN);
            press(ws, act(ZoneAct::Check));
        }
        "zone-records" => saved(ws),
        "sheet-zone-add" => {
            saved(ws);
            add_one(ws);
        }
        "sheet-zone-edit" | "sheet-zone-delete" => {
            saved(ws);
            let wp = "wp.example.org";
            let there = |ws: &Ws| match &ws.zone_ui.records {
                Records::Shown(list) => list.iter().find(|r| r.record.name == wp).cloned(),
                Records::NotRead | Records::Failed(_) => None,
            };
            if there(ws).is_none() {
                add_one(ws);
                press(ws, act(ZoneAct::Add));
            }
            let shown = Box::new(there(ws).ok_or("the record of the scene is not in the list")?);
            press(ws, act(ZoneAct::Sheet(if name == "sheet-zone-edit" { ZoneSheet::Edit(shown) } else { ZoneSheet::Delete(shown) })));
        }
        other => return Err(format!("no scene named {other} here")),
    }
    Ok(())
}
