//! [`AzulEngine`]: the engine over azul's HTTP client.

use std::path::Path;
#[cfg(feature = "test-hooks")]
use std::path::PathBuf;

use azul::{
    misc::{InstallKind as AzInstallKind, ReleaseInfo},
    str::String as AzString,
};
use azul_storage::{
    trust::{host_of_url, is_azlin_host},
    HttpCall, HttpReply, Transport,
};
use azul_storage_azul::azul_transport::AzulTransport;

use super::{
    engine::ListEngine, unix_now, AzulEngine, Check, CheckRequest, InstallKind, Place, Release,
    UpdateEngine, UpdatePolicy, Verified,
};
#[cfg(not(feature = "test-hooks"))]
use crate::anchors::NOT_AVAILABLE;

/// What the requests say about who asks: no app, no version, no computer.
const USER_AGENT: &str = "Azlin";

fn az(text: &str) -> AzString {
    AzString::from(text)
}

fn path_text(path: &Path) -> AzString {
    AzString::from(path.to_string_lossy().as_ref())
}

/// The two pools of the apps: our own hosts are reached over the one that pins their authorities, every
/// other source over the one that follows the app's roots.
struct Web {
    azlin: AzulTransport,
    foreign: AzulTransport,
}

impl Web {
    fn new() -> Web {
        Web {
            azlin: AzulTransport::azlin(USER_AGENT),
            foreign: AzulTransport::foreign(USER_AGENT),
        }
    }
}

impl Transport for Web {
    fn send(&self, call: &HttpCall) -> Result<HttpReply, String> {
        if host_of_url(&call.url).is_some_and(|host| is_azlin_host(&host)) {
            self.azlin.send(call)
        } else {
            self.foreign.send(call)
        }
    }
}

impl UpdateEngine for AzulEngine {
    fn check(&self, q: &CheckRequest<'_>) -> Check {
        match q.policy {
            UpdatePolicy::Signed(roots) => {
                ListEngine::new(&Web::new(), &self.kept).check(q, roots, unix_now())
            }
            UpdatePolicy::DigestOnly => unsigned::check(q),
        }
    }

    fn stage(
        &self,
        app: &str,
        release: &Release,
        staging_dir: &Path,
        policy: &UpdatePolicy,
        marks: &Place,
    ) -> Result<Verified, String> {
        match policy {
            UpdatePolicy::Signed(roots) => ListEngine::new(&Web::new(), &self.kept).stage(
                app,
                release,
                staging_dir,
                roots,
                marks,
                unix_now(),
            ),
            UpdatePolicy::DigestOnly => unsigned::stage(app, release, staging_dir, &marks.folder()),
        }
    }

    fn verify(
        &self,
        app: &str,
        file: &Path,
        release: &Release,
        policy: &UpdatePolicy,
        marks: &Place,
    ) -> Result<Verified, String> {
        match policy {
            UpdatePolicy::Signed(roots) => ListEngine::new(&Web::new(), &self.kept).verify(
                app,
                file,
                release,
                roots,
                marks,
                unix_now(),
            ),
            UpdatePolicy::DigestOnly => unsigned::verify(app, file, release, &marks.folder()),
        }
    }

    fn install_kind(&self, program: &Path) -> InstallKind {
        match AzInstallKind::detect_for(path_text(program)) {
            AzInstallKind::SystemPackageManager => InstallKind::SystemPackageManager,
            AzInstallKind::Snap => InstallKind::Snap,
            AzInstallKind::Flatpak => InstallKind::Flatpak,
            AzInstallKind::WindowsStore => InstallKind::WindowsStore,
            AzInstallKind::UserWritable => InstallKind::UserWritable,
            AzInstallKind::ReadOnly => InstallKind::ReadOnly,
            // a store delivers the updates of such a program: nobody here may replace it
            AzInstallKind::AppStore => InstallKind::ReadOnly,
        }
    }

    fn draw_cohort(&self) -> u8 {
        ReleaseInfo::draw_rollout_bucket()
    }

    fn within_window(&self, rule: &str, now_unix: u64) -> bool {
        rule.trim().is_empty() || ReleaseInfo::within_maintenance_window(az(rule), now_unix)
    }
}

/// A shipped build has no way to an unsigned update: only a test build makes the policy, and only a test
/// build has code for it.
#[cfg(not(feature = "test-hooks"))]
mod unsigned {
    use super::{Check, CheckRequest, Path, Release, Verified, NOT_AVAILABLE};

    pub(super) fn check(_: &CheckRequest<'_>) -> Check {
        Check::Failed(NOT_AVAILABLE.to_string())
    }

    pub(super) fn stage(_: &str, _: &Release, _: &Path, _: &Path) -> Result<Verified, String> {
        Err(NOT_AVAILABLE.to_string())
    }

    pub(super) fn verify(_: &str, _: &Path, _: &Release, _: &Path) -> Result<Verified, String> {
        Err(NOT_AVAILABLE.to_string())
    }
}

/// A test build whose config spells `updates.allow_unsigned`: azul's own updater reads its JSON
/// manifest and checks the digest pin. The window tests serve such a manifest.
#[cfg(feature = "test-hooks")]
mod unsigned {
    use azul::{
        callbacks::{UpdateAudience, UpdateCheckResult, UpdateStageResult},
        vec::StringPairVec,
    };

    use super::{
        super::Audience, az, path_text, Check, CheckRequest, Path, PathBuf, Release, ReleaseInfo,
        Verified,
    };

    /// azul's `ReleaseInfo` of a kept release.
    fn release_info(r: &Release) -> ReleaseInfo {
        ReleaseInfo {
            version: az(&r.version),
            download_url: az(&r.download_url),
            changelog_md_url: az(""),
            changelog_md_inline: az(""),
            digest: az(&r.digest),
            signature: az(""),
            signing_key_statement: az(""),
            signing_key_statement_sig: az(""),
            release_statement: az(""),
            release_statement_sig: az(""),
            download_headers: StringPairVec::from_vec(Vec::new()),
        }
    }

    pub(super) fn check(q: &CheckRequest<'_>) -> Check {
        let audience = match q.audience {
            Audience::Gated => UpdateAudience::AutoUpdate,
            Audience::NotifyOnly => UpdateAudience::NotifyOnly,
            Audience::Tester => UpdateAudience::Tester,
        };
        match ReleaseInfo::check_program(
            az(q.manifest_url),
            az(q.current_version),
            az(q.channel.name()),
            path_text(&unsigned_state(&q.marks.folder())),
            q.cohort,
            audience,
        ) {
            UpdateCheckResult::UpToDate => Check::UpToDate,
            UpdateCheckResult::Available(r) => Check::Available(Release {
                version: r.version.as_str().to_string(),
                channel: q.channel.name().to_string(),
                download_url: r.download_url.as_str().to_string(),
                digest: r.digest.as_str().to_string(),
                ..Release::default()
            }),
            UpdateCheckResult::Error(why) => Check::Failed(why.as_str().to_string()),
        }
    }

    pub(super) fn stage(
        app: &str,
        release: &Release,
        staging_dir: &Path,
        state_dir: &Path,
    ) -> Result<Verified, String> {
        verified(release_info(release).stage(
            az(app),
            path_text(staging_dir),
            az(""),
            true,
            path_text(&unsigned_state(state_dir)),
        ))
    }

    pub(super) fn verify(
        app: &str,
        file: &Path,
        release: &Release,
        state_dir: &Path,
    ) -> Result<Verified, String> {
        verified(release_info(release).verify_staged(
            az(app),
            path_text(file),
            az(""),
            true,
            path_text(&unsigned_state(state_dir)),
        ))
    }

    /// azul's updater keeps a file of its own under the same name: it gets a folder of its own.
    fn unsigned_state(state_dir: &Path) -> PathBuf {
        state_dir.join("unsigned")
    }

    fn verified(result: UpdateStageResult) -> Result<Verified, String> {
        match result {
            UpdateStageResult::Staged(staged) => Verified::of(PathBuf::from(staged.path.as_str())),
            UpdateStageResult::Error(why) => Err(why.as_str().to_string()),
        }
    }
}
