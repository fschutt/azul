//! `azdrive backup status`: every set on the drive with what it holds, and which ones only grow. It asks
//! the drive and not this computer: a container that keeps nothing between two runs leaves no status file
//! anywhere, and its sets are the ones that grow.

use azul_storage::verbs::retention;
use serde_json::json;

use super::{
    backup,
    exit::{from_ops, Failure},
    session, timefmt, Ctx,
};

/// `azdrive backup status`
///
/// # Errors
///
/// A failure with the exit status of its cause.
pub fn status(cx: &mut Ctx<'_, '_>) -> Result<(), Failure> {
    const WHAT: &str = "backup status";
    if !cx.parsed.positionals.is_empty() {
        return Err(Failure::usage("backup status: takes no arguments. The backups of one set: azdrive backup list SET"));
    }
    let folder = backup::folder_of(cx.settings)?;
    let session = session::open(cx.settings, cx.parts)?;
    let drive = session.handle.drive();
    let mut text = String::new();
    for set in backup::sets_in(cx, drive, WHAT)? {
        let base = backup::set_base(cx.settings, &folder, &set)?;
        let sum = retention::summary(drive, &base).map_err(|e| from_ops(&e, WHAT))?;
        if sum.backups == 0 {
            continue;
        }
        if cx.settings.json {
            let line = json!({
                "set": set,
                "backups": sum.backups,
                "bytes": sum.bytes,
                "newest": sum.newest,
                "old_backups_removed": !sum.only_grows,
            });
            text.push_str(&format!("{line}\n"));
        } else {
            let many = if sum.backups == 1 { "backup" } else { "backups" };
            let grows = if sum.only_grows { ", old backups are not removed" } else { "" };
            text.push_str(&format!(
                "{set}: {} {many}, {}, the newest of {} UTC{grows}\n",
                sum.backups,
                timefmt::size(sum.bytes),
                timefmt::utc(sum.newest)
            ));
        }
    }
    cx.print(&text)
}
