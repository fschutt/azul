//! The scenes of the move of a domain's DNS to Cloudflare: the card on the names page of the shop
//! `shop.example` (its names are at GoDaddy) and the sheet over it, page by page. The world of a scene
//! is `ws_move_fakes::MoveWorld`: the account of the testbeds, old name servers that answer from a
//! table, a registry the scene changes the way the user does at the seller, and a clock that only
//! counts. **No scene reaches a real name server, registrar or Cloudflare account.**
//!
//! | scene | what it shows |
//! |---|---|
//! | `names-move` | the names page of the shop: the card offers "Move DNS" |
//! | `names-move-waiting` | the same card of a move that waits for the name servers |
//! | `sheet-move-intro` | what happens, the field for the key |
//! | `sheet-move-failed` | a key that Cloudflare does not accept: nothing was made |
//! | `sheet-move-review` | the table: the old lines against what Cloudflare holds |
//! | `sheet-move-paste` | after a pasted zone file: the line the questions could not read is in |
//! | `sheet-move-confirm-copy` | what is added, and where |
//! | `sheet-move-copied` | after the lines were added |
//! | `sheet-move-dnssec` | DNSSEC is on at the registry: the way on is off |
//! | `sheet-move-servers` | the two new name servers, the old ones, "I changed them" |
//! | `sheet-move-wait-old` | the registry still shows the old name servers |
//! | `sheet-move-wait-new` | the registry shows Cloudflare's; Cloudflare was asked to check |
//! | `sheet-move-verify` | the zone is active; one line at Cloudflare has another value |
//! | `sheet-move-done` | every line is found at the new name servers |
//! | `sheet-move-back-confirm` | what "Undo move" does |
//! | `sheet-move-back-done` | the old name servers, to put back at the seller |
//! | `sheet-move-reopened` | after a restart: the saved state brings the wait back |

use azworkspace_core::{
    admin_model,
    move_dns::{Dnssec, Wait},
};

use crate::{
    ws::Ws,
    ws_e2e::{press, reset},
    ws_fakes::{CASE_NO_TEMPLATE, SAMPLE_CF_TOKEN},
    ws_jobs::{self, WsJob},
    ws_move_dns::{act, step_name, MoveAct, MoveUi},
    ws_move_fakes::MoveWorld,
    ws_nav::Section,
};

/// The scenes this file makes.
static SCENES: &[&str] = &[
    "names-move",
    "names-move-waiting",
    "sheet-move-intro",
    "sheet-move-failed",
    "sheet-move-review",
    "sheet-move-paste",
    "sheet-move-confirm-copy",
    "sheet-move-copied",
    "sheet-move-dnssec",
    "sheet-move-servers",
    "sheet-move-wait-old",
    "sheet-move-wait-new",
    "sheet-move-verify",
    "sheet-move-done",
    "sheet-move-back-confirm",
    "sheet-move-back-done",
    "sheet-move-reopened",
];

/// Whether `name` is one of them.
pub(crate) fn is_scene(name: &str) -> bool {
    SCENES.contains(&name)
}

/// A zone file the scenes paste: the service line that asking cannot read, a line of a type the app
/// does not copy, and a line of a name outside the domain.
const PASTED: &str = "$ORIGIN shop.example.\n$TTL 3600\n_imaps._tcp IN SRV 0 1 993 mail.shop.example.\n@ IN HINFO \"PC\" \"Linux\"\nother.example. IN A 203.0.113.99\n";

/// A key that is no key of the account of the scenes.
const WRONG_KEY: &str = "not-the-key-0000000000000000000000000";

/// What the state op calls what the last look at the registry found.
fn wait_name(wait: &Wait) -> &'static str {
    match wait {
        Wait::Old { .. } => "old",
        Wait::Mixed { .. } => "mixed",
        Wait::Other { .. } => "other",
        Wait::New { asked: true } => "new-asked",
        Wait::New { asked: false } => "new",
        Wait::Active => "active",
        Wait::CouldNotAsk(_) => "could-not-ask",
        Wait::Trouble(_) => "trouble",
    }
}

/// What the state op calls what the registry holds about DNSSEC.
fn dnssec_name(dnssec: &Dnssec) -> &'static str {
    match dnssec {
        Dnssec::Off => "off",
        Dnssec::On(_) => "on",
        Dnssec::Unknown(_) => "unknown",
    }
}

/// The keys the move adds to the state op.
pub(crate) fn add_state(state: &mut serde_json::Value, ws: &Ws) {
    let ui = &ws.mover;
    let rows = ui.review.as_ref().map(|review| review.rows.len()).unwrap_or_default();
    let count = |kind: azworkspace_core::move_dns::RowState| ui.review.as_ref().map_or(0, |review| review.count(kind));
    let (found, asked) = ui.verification.as_ref().map_or((0, 0), |v| (v.rows.iter().filter(|row| row.state == azworkspace_core::dns_records::State::Found).count(), v.rows.len()));
    let registry = ws.services.mover.world.as_ref().map(|world| world.account().desk.delegations().get(&ui.domain).join(",")).unwrap_or_default();
    let keys = serde_json::json!({
        "move_phase": ui.phase.name(),
        "move_domain": ui.domain,
        "move_step": ui.session.as_ref().map_or("none", |session| step_name(session.step)),
        "move_known": ui.known.len(),
        "move_key_kept": ui.key_kept,
        "move_rows": rows,
        "move_rows_to_copy": count(azworkspace_core::move_dns::RowState::ToCopy),
        "move_rows_copied": count(azworkspace_core::move_dns::RowState::Copied),
        "move_rows_different": count(azworkspace_core::move_dns::RowState::Different),
        "move_rows_cannot": count(azworkspace_core::move_dns::RowState::CannotCopy),
        "move_dnssec": ui.dnssec.as_ref().map_or("none", dnssec_name),
        "move_wait": ui.wait.as_ref().map_or("none", wait_name),
        "move_checked": asked,
        "move_found": found,
        "move_problem": ui.problem.as_ref().map(|why| why.key.clone()).unwrap_or_default(),
        "move_new_servers": ui.new_servers().join(","),
        "move_old_servers": ui.old_servers().join(","),
        "move_registry": registry,
        "move_draft_key": !ws.drafts.move_key.is_empty(),
    });
    if let (Some(into), Some(from)) = (state.as_object_mut(), keys.as_object()) {
        into.extend(from.iter().map(|(name, value)| (name.clone(), value.clone())));
    }
}

/// The world of the scene, or why there is none (a run for users has the real one).
fn world(ws: &Ws) -> Result<MoveWorld, String> {
    ws.services.mover.world.clone().ok_or_else(|| "the scenes of the move need the sample world".to_string())
}

/// `domain` is added with the mail lines of the first server, and its names are looked up.
fn add_case(ws: &mut Ws, domain: &str) {
    let limits = ws.limits.clone();
    let server = ws.workspace.servers.first().map(|s| s.id.clone()).unwrap_or_default();
    let _added = ws.workspace.add_domain(domain, &limits);
    let _planned = ws.workspace.plan_mail_records(domain, &server);
    ws.domain_view(domain);
    let services = ws.services.clone();
    let answer = ws_jobs::run(WsJob::Discover { domain: domain.to_string(), services }, &ws.limits);
    ws_jobs::apply(ws, answer);
}

/// The shop and its names page. The world is the sample world.
fn names_page(ws: &mut Ws) -> Result<MoveWorld, String> {
    reset(ws, admin_model::sample());
    add_case(ws, CASE_NO_TEMPLATE);
    ws.open_section(Section::Domains);
    ws.tab = 1;
    ws.domain_open = Some(CASE_NO_TEMPLATE.to_string());
    world(ws)
}

/// "Move DNS" pressed: the sheet opens and what was saved is read.
fn open(ws: &mut Ws) -> Result<MoveWorld, String> {
    let world = names_page(ws)?;
    press(ws, act(MoveAct::Open(CASE_NO_TEMPLATE.to_string())));
    Ok(world)
}

/// The key typed and "Start" pressed: the zone is made, the old lines are read.
fn review(ws: &mut Ws) -> Result<MoveWorld, String> {
    let world = open(ws)?;
    ws.drafts.move_key = azul_crypto::SecretText::new(SAMPLE_CF_TOKEN);
    press(ws, act(MoveAct::Start));
    Ok(world)
}

/// The lines are added.
fn copied(ws: &mut Ws) -> Result<MoveWorld, String> {
    let world = review(ws)?;
    press(ws, act(MoveAct::AskCopy));
    press(ws, act(MoveAct::Copy));
    Ok(world)
}

/// The page of the name servers.
fn servers(ws: &mut Ws) -> Result<MoveWorld, String> {
    let world = copied(ws)?;
    press(ws, act(MoveAct::ToServers));
    Ok(world)
}

/// "I changed them" pressed while the registry still shows the old name servers.
fn wait_old(ws: &mut Ws) -> Result<MoveWorld, String> {
    let world = servers(ws)?;
    press(ws, act(MoveAct::Switched));
    Ok(world)
}

/// The user changed the name servers at the seller, and pressed "I changed them".
fn switched(ws: &mut Ws, checks_to_activate: u32) -> Result<MoveWorld, String> {
    let world = servers(ws)?;
    world.account().desk.activate_at_check(checks_to_activate);
    if !world.switch_to_cloudflare(CASE_NO_TEMPLATE) {
        return Err("the zone of the shop is not at the account".to_string());
    }
    press(ws, act(MoveAct::Switched));
    Ok(world)
}

/// Puts the window into the scene `name`.
pub(crate) fn scene(ws: &mut Ws, name: &str) -> Result<(), String> {
    match name {
        "names-move" => {
            names_page(ws)?;
        }
        "names-move-waiting" => {
            wait_old(ws)?;
            press(ws, act(MoveAct::Close));
        }
        "sheet-move-intro" => {
            open(ws)?;
        }
        "sheet-move-failed" => {
            open(ws)?;
            ws.drafts.move_key = azul_crypto::SecretText::new(WRONG_KEY);
            press(ws, act(MoveAct::Start));
        }
        "sheet-move-review" => {
            review(ws)?;
        }
        "sheet-move-paste" => {
            review(ws)?;
            ws.drafts.move_file = PASTED.to_string();
            press(ws, act(MoveAct::Paste));
        }
        "sheet-move-confirm-copy" => {
            review(ws)?;
            press(ws, act(MoveAct::AskCopy));
        }
        "sheet-move-copied" => {
            copied(ws)?;
        }
        "sheet-move-dnssec" => {
            let world = names_page(ws)?;
            world.set_ds(CASE_NO_TEMPLATE, 1);
            press(ws, act(MoveAct::Open(CASE_NO_TEMPLATE.to_string())));
            ws.drafts.move_key = azul_crypto::SecretText::new(SAMPLE_CF_TOKEN);
            press(ws, act(MoveAct::Start));
            press(ws, act(MoveAct::AskCopy));
            press(ws, act(MoveAct::Copy));
            press(ws, act(MoveAct::ToServers));
        }
        "sheet-move-servers" => {
            servers(ws)?;
        }
        "sheet-move-wait-old" => {
            wait_old(ws)?;
        }
        "sheet-move-wait-new" => {
            switched(ws, 2)?;
        }
        "sheet-move-verify" => {
            switched(ws, 1)?;
        }
        "sheet-move-done" => {
            // the scan of Cloudflare finds the one line the old servers hold, with the same value
            let world = names_page(ws)?;
            world.account().desk.quick_scan(CASE_NO_TEMPLATE, &[("A", CASE_NO_TEMPLATE, "203.0.113.80", None), ("A", "mail.shop.example", "203.0.113.7", None)]);
            press(ws, act(MoveAct::Open(CASE_NO_TEMPLATE.to_string())));
            ws.drafts.move_key = azul_crypto::SecretText::new(SAMPLE_CF_TOKEN);
            press(ws, act(MoveAct::Start));
            press(ws, act(MoveAct::AskCopy));
            press(ws, act(MoveAct::Copy));
            press(ws, act(MoveAct::ToServers));
            world.switch_to_cloudflare(CASE_NO_TEMPLATE);
            press(ws, act(MoveAct::Switched));
        }
        "sheet-move-back-confirm" => {
            wait_old(ws)?;
            press(ws, act(MoveAct::AskBack));
        }
        "sheet-move-back-done" => {
            wait_old(ws)?;
            press(ws, act(MoveAct::AskBack));
            press(ws, act(MoveAct::Back));
        }
        "sheet-move-reopened" => {
            wait_old(ws)?;
            // the window is closed and opened again: only the saved state is left
            press(ws, act(MoveAct::Close));
            ws.mover = MoveUi::default();
            press(ws, act(MoveAct::Open(CASE_NO_TEMPLATE.to_string())));
        }
        other => return Err(format!("no scene named {other}")),
    }
    ws.notice = None;
    Ok(())
}

#[cfg(test)]
#[path = "ws_e2e_move_dns_test.rs"]
mod ws_e2e_move_dns_test;
