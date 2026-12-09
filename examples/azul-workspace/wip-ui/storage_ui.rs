//! Generic Storage tab (`azws_desk_people_storage_v1.svg` right): reuses the shared storage
//! endpoint & team drive fields (`storage::section`), with zero hard-coded storage tier sizes.

use azul::prelude::*;
use azul_appkit::{l10n::t, look, pieces};

use crate::{
    console::{notice_bar, pill, s},
    storage, Manager,
};

pub(crate) fn screen(m: &Manager, app: &RefAny) -> Dom {
    let has_custom = m.storage.server.is_some() || m.storage.team_drive.is_some();
    let status_card = if has_custom {
        pieces::flex_row(
            "gap: 10px; padding: 10px 12px; border-radius: 4px; border: 1px solid system:separator; \
             background: system:window-background;",
            vec![
                pill(t("azworkspace-badge-configured"), "ok"),
                pieces::text(format!(
                    "{} (drive: {})",
                    m.storage.server.as_deref().unwrap_or("storage.azlin.io"),
                    m.storage.team_drive.as_deref().unwrap_or("-")
                )),
            ],
        )
    } else {
        pieces::flex_row(
            "gap: 10px; padding: 10px 12px; border-radius: 4px; border: 1px solid system:separator; \
             background: system:window-background;",
            vec![
                pill(t("azworkspace-badge-note"), "warn"),
                pieces::text(t("azworkspace-storage-skip-warning")),
            ],
        )
    }
    .with_id(s("workspace-storage-status"));

    let mut children = vec![
        look::header_line(
            "workspace-storage-header",
            "cloud",
            pieces::text(t("azworkspace-storage-tab-intro")),
        ),
        look::section(
            "azworkspace-storage-endpoint-band",
            pieces::column("gap: 8px;", vec![storage::section(m, app), status_card]),
        ),
    ];
    if let Some(notice) = notice_bar(m) {
        children.push(notice);
    }
    look::options_pane("workspace-storage-pane", children)
}
