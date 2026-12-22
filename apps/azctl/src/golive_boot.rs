//! Go-live > Boot media: what a new server starts from. The system image's ISO (the active or a
//! checked version of an image line, checked against its signed manifest as it is saved) and the
//! server's config disk (its settings file on a small disk labelled for the server's start), each
//! saved where the operator picks, with its size and SHA-256 to compare after the upload. Both are
//! attached through the server's management board as virtual media.
//!
//! The Add-server wizard's Register step shows the same config disk card for the server it just
//! registered ([`after_register`]).

use azctl::api::{BootDoc, ImagesDoc, SavedMedia};
use azul::prelude::*;

use crate::golive::{self, pick, GAct, GField, Reply, SaveFor, StepStatus};
use crate::l10n::{t, t_args, tr, Arg};
use crate::model::Body;
use crate::pages::{place, Page};
use crate::ui::{card_help, facts_words, form_row, info, note, quiet, vcol, Tone};
use crate::{Act, AzCtl};

/// The image lines with a checked or active version, each once (value and words alike).
#[must_use]
pub fn image_lines(images: Option<&ImagesDoc>) -> Vec<(String, String)> {
    let mut out: Vec<(String, String)> = Vec::new();
    for i in images.map(|d| d.images.as_slice()).unwrap_or_default() {
        if bootable(&i.state) && !out.iter().any(|(v, _)| *v == i.image_slug) {
            out.push((i.image_slug.clone(), i.image_slug.clone()));
        }
    }
    out
}

/// Whether an image in `state` may be saved as boot media: only a checked or active one.
#[must_use]
pub fn bootable(state: &str) -> bool {
    matches!(state, "verified" | "active")
}

/// The versions of `line` that may be saved, the active one first (its words say so).
#[must_use]
pub fn versions(images: Option<&ImagesDoc>, line: &str) -> Vec<(String, String)> {
    let mut rows: Vec<&azctl::api::ImageRow> = images
        .map(|d| d.images.iter().filter(|i| i.image_slug == line && bootable(&i.state)).collect())
        .unwrap_or_default();
    rows.sort_by_key(|i| i.state != "active");
    rows.iter()
        .map(|i| {
            let words = if i.state == "active" {
                t_args("azctl-golive-boot-version-active", &[("version", Arg::from(i.version.as_str()))])
            } else {
                i.version.clone()
            };
            (i.version.clone(), words)
        })
        .collect()
}

/// The servers a config disk can be made for, the ones waiting for their first start first.
#[must_use]
pub fn servers(boot: Option<&BootDoc>) -> Vec<(String, String)> {
    let mut srcs: Vec<&azctl::api::ConfigSource> = boot.map(|b| b.sources.iter().collect()).unwrap_or_default();
    srcs.sort_by_key(|c| !c.waiting);
    srcs.iter()
        .map(|c| {
            let words = if c.waiting {
                t_args("azctl-golive-boot-server-waiting", &[("server", Arg::from(c.server.as_str()))])
            } else {
                c.server.clone()
            };
            (c.server.clone(), words)
        })
        .collect()
}

/// The ISO's proposed file name.
#[must_use]
pub fn iso_name(line: &str, version: &str) -> String {
    format!("{line}-{version}.iso")
}

/// The config disk's proposed file name.
#[must_use]
pub fn disk_name(server: &str) -> String {
    format!("azlinesp-{server}.img")
}

/// The boot media step's status: a server waiting for its first start needs its media.
#[must_use]
pub fn status(boot: Option<&BootDoc>) -> StepStatus {
    let Some(b) = boot else {
        return golive::unread();
    };
    if let Some(first) = b.waiting.first() {
        return StepStatus::to_do(t_args(
            "azctl-golive-boot-status-waiting",
            &[("server", Arg::from(first.as_str())), ("n", Arg::from(b.waiting.len()))],
        ));
    }
    if b.sources.is_empty() {
        StepStatus::not_needed(t("azctl-golive-boot-status-none"))
    } else {
        StepStatus::done(t("azctl-golive-boot-status-started"))
    }
}

fn images(s: &AzCtl) -> Option<&ImagesDoc> {
    match s.doc(golive::IMAGES_KEY).map(|d| &d.body) {
        Some(Body::Images(d)) => Some(d),
        _ => None,
    }
}

/// Save the ISO and Save the config disk: the choices checked, then the save dialog.
pub(crate) fn act(app: &RefAny, s: &mut AzCtl, _info: &mut CallbackInfo, a: &GAct) {
    match a {
        GAct::SaveIso => {
            let lines = image_lines(images(s));
            let line = golive::picked(s, GField::ImageLine, &lines);
            let version = golive::picked(s, GField::ImageVersion, &versions(images(s), &line));
            if line.is_empty() || version.is_empty() {
                golive::refuse(s, &t("azctl-golive-boot-err-no-image"));
                return;
            }
            let name = iso_name(&line, &version);
            golive::save_dialog(
                app,
                SaveFor::Media {
                    slug: line,
                    version,
                    artifact: "iso".to_string(),
                },
                &name,
            );
        }
        GAct::SaveConfigDisk(given) => {
            let server = given
                .clone()
                .unwrap_or_else(|| golive::picked(s, GField::BootServer, &servers(golive::boot_doc(s))));
            if server.is_empty() {
                golive::refuse(s, &t("azctl-golive-boot-err-no-server"));
                return;
            }
            let name = disk_name(&server);
            golive::save_dialog(app, SaveFor::ConfigDisk { server }, &name);
        }
        _ => {}
    }
}

/// What was saved: where, how large, its SHA-256 with a copy button.
fn saved_facts(saved: &SavedMedia, app: &RefAny) -> Dom {
    vcol(
        "gap: 4px; min-width: 0px;",
        vec![
            facts_words(vec![
                (t("azctl-golive-boot-saved-at"), saved.path.clone()),
                (
                    t("azctl-golive-boot-saved-size"),
                    crate::format::bytes(i64::try_from(saved.bytes).unwrap_or(i64::MAX)),
                ),
            ]),
            crate::view::copyable("azctl-golive-boot-sha256", &saved.sha256, app),
        ],
    )
}

/// The answer of a save, if one is in `key`.
fn saved<'a>(s: &'a AzCtl, key: &str) -> Option<&'a SavedMedia> {
    match golive::reply(s, key) {
        Some(Reply::Saved(m)) => Some(m),
        _ => None,
    }
}

/// The image card: the line, the version, Save the ISO.
fn image_card(s: &AzCtl, app: &RefAny) -> Dom {
    let mut body = vcol("gap: 8px; min-width: 0px;", Vec::new());
    let imgs = images(s);
    let lines = image_lines(imgs);
    if lines.is_empty() {
        body.add_child(note(tr("azctl-golive-boot-no-image"), Tone::Warn));
        body.add_child(form_row(vec![crate::ui::button(
            "azctl-golive-open-images",
            "golive-open-images",
            app,
            Act::Page(Page::Images),
        )]));
    } else {
        let line = golive::picked(s, GField::ImageLine, &lines);
        body.add_child(form_row(vec![
            pick("azctl-golive-boot-line", GField::ImageLine, &lines, s, app, "golive-boot-line", 240.0),
            pick(
                "azctl-golive-boot-version",
                GField::ImageVersion,
                &versions(imgs, &line),
                s,
                app,
                "golive-boot-version",
                220.0,
            ),
            info("azctl-golive-boot-version-tip"),
        ]));
        body.add_child(form_row(vec![golive::primary("azctl-golive-boot-save-iso", "golive-save-iso", app, GAct::SaveIso)]));
    }
    let _ = golive::slot(s, app, golive::MEDIA_KEY, "azctl-golive-boot-iso", &mut body);
    if let Some(m) = saved(s, golive::MEDIA_KEY) {
        body.add_child(saved_facts(m, app));
    }
    card_help("azctl-golive-boot-iso", "azctl-golive-boot-iso-tip", Vec::new(), body)
}

/// The config disk card: the server, Save the config disk, and what was saved.
fn config_card(s: &AzCtl, app: &RefAny, only: Option<&str>) -> Dom {
    let mut body = vcol("gap: 8px; min-width: 0px;", Vec::new());
    let boot = golive::boot_doc(s);
    let mut choices = servers(boot);
    if let Some(server) = only {
        choices.retain(|(v, _)| v == server);
    }
    if choices.is_empty() {
        body.add_child(quiet(tr("azctl-golive-boot-no-server")));
    } else {
        if only.is_none() {
            body.add_child(form_row(vec![pick(
                "azctl-golive-boot-server",
                GField::BootServer,
                &choices,
                s,
                app,
                "golive-boot-server",
                260.0,
            )]));
        }
        let server = only.map_or_else(|| golive::picked(s, GField::BootServer, &choices), str::to_string);
        let source = boot.and_then(|b| b.sources.iter().find(|c| c.server == server));
        if source.is_some_and(|c| !c.offsite) {
            body.add_child(note(tr("azctl-golive-boot-no-offsite"), Tone::Warn));
        }
        body.add_child(form_row(vec![
            golive::primary(
                "azctl-golive-boot-save-disk",
                "golive-save-disk",
                app,
                GAct::SaveConfigDisk(only.map(str::to_string)),
            ),
            info("azctl-golive-boot-disk-tip"),
        ]));
    }
    let _ = golive::slot(s, app, golive::CONFIG_DISK_KEY, "azctl-golive-boot-disk", &mut body);
    if let Some(m) = saved(s, golive::CONFIG_DISK_KEY) {
        body.add_child(saved_facts(m, app));
    }
    card_help("azctl-golive-boot-disk", "azctl-golive-boot-disk-help", Vec::new(), body)
}

/// How the two media start the server, in steps.
fn attach_card(app: &RefAny) -> Dom {
    let mut body = vcol("gap: 4px; min-width: 0px;", Vec::new());
    body.add_child(crate::ui::para(tr("azctl-golive-boot-attach"), ""));
    for key in ["azctl-golive-boot-attach-1", "azctl-golive-boot-attach-2", "azctl-golive-boot-attach-3"] {
        body.add_child(quiet(tr(key)));
    }
    body.add_child(form_row(vec![crate::ui::button(
        "azctl-golive-open-wizard",
        "golive-open-wizard",
        app,
        Act::Section(Page::Servers, place::SERVERS_ADD),
    )]));
    card_help("azctl-golive-boot-attach-title", "azctl-golive-boot-attach-tip", Vec::new(), body)
}

/// The screen: the ISO, the config disk, how they are attached.
pub fn view(col: &mut Dom, s: &AzCtl, app: &RefAny) {
    let _ = golive::slot(s, app, golive::BOOT_KEY, "azctl-golive-section-boot", col);
    col.add_child(image_card(s, app));
    col.add_child(config_card(s, app, None));
    col.add_child(attach_card(app));
}

/// The Add-server wizard's Register step, once `server` is registered: its config disk and the
/// ISO, instead of instructions for a terminal.
pub fn after_register(body: &mut Dom, s: &AzCtl, app: &RefAny, server: &str) {
    body.add_child(config_card(s, app, Some(server)));
    body.add_child(image_card(s, app));
    body.add_child(attach_card(app));
}

#[cfg(test)]
#[path = "tests/golive_boot_tests.rs"]
mod tests;
