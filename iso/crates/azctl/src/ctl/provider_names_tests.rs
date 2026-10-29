//! The owner (2026-10-29): no provider is hard-coded. A provider is configuration (a name the
//! operator picks, a provider type, that type's fields), and a provider's name appears only where
//! its type is defined: the type's module under `ctl/providers/adapters/` (its id, its label, the
//! calls of its API), its recorded API answers under `iso/fixtures/<type id>*/`, and the type's own
//! section of iso/docs/PROVIDERS.md. Everything else speaks of "a provider of type X" or of what
//! the provider does. `planning/` (market research and the business plan) and `notes/` (history)
//! keep the names they were written with, and `design/azdrive-ui/` is a copy of AzDrive's strings,
//! which the azul repository owns.
//!
//! This file names the providers it looks for, so it is not looked at itself.

use std::path::Path;

/// The providers, their products and their location codes, lower case; a hit is a whole word
/// (no letter or digit on either side).
const NAMES: [&str; 22] = [
    "hetzner",
    "hcloud",
    "robot",
    "storage box",
    "storagebox",
    "your-server.de",
    "your-storagebox",
    "fsn1",
    "nbg1",
    "hel1",
    "backblaze",
    "backblazeb2",
    "rackrental",
    "leaseweb",
    "ovh",
    "ovhcloud",
    "scaleway",
    "wasabi",
    "contabo",
    "netcup",
    "digitalocean",
    "vultr",
];

/// The provider types whose modules may name their provider: their recorded answers live in
/// `iso/fixtures/<id>*/` (`hetzner-cloud-dns` is the DNS type's second API).
const TYPE_IDS: [&str; 3] = ["hetzner-robot", "hetzner-cloud", "hetzner-dns"];

/// The paths that keep their names, as prefixes of the repository's paths.
const KEPT: [&str; 5] = [
    "planning/",
    "notes/",
    "design/azdrive-ui/",
    "iso/crates/azctl/src/ctl/providers/adapters/",
    "iso/crates/azctl/src/ctl/provider_names_tests.rs",
];

/// The files that still name providers, until PROVIDERS27 has made each of them provider-neutral:
/// the list only shrinks, and goes when it is empty.
const PENDING: [&str; 139] = [
    "README.md",
    "apps/azctl/docs/UI.md",
    "apps/azctl/e2e/azctl_gui_e2e.py",
    "apps/azctl/e2e/fake_azctl.py",
    "apps/azctl/fixtures/block-order-done.json",
    "apps/azctl/fixtures/block-order-plan.json",
    "apps/azctl/fixtures/block-placement.json",
    "apps/azctl/fixtures/config-set-done.json",
    "apps/azctl/fixtures/config-show.json",
    "apps/azctl/fixtures/dns-check.json",
    "apps/azctl/fixtures/dns-failover-enable-plan.json",
    "apps/azctl/fixtures/finance-assets.json",
    "apps/azctl/fixtures/finance-costs-model.json",
    "apps/azctl/fixtures/finance-costs.json",
    "apps/azctl/fixtures/firewall-status.json",
    "apps/azctl/fixtures/hetzner-status.json",
    "apps/azctl/fixtures/image-activate-plan.json",
    "apps/azctl/fixtures/image-list.json",
    "apps/azctl/fixtures/node-provision-plan.json",
    "apps/azctl/fixtures/overflow-up-plan.json",
    "apps/azctl/fixtures/profile-list.json",
    "apps/azctl/fixtures/server-add-done.json",
    "apps/azctl/fixtures/server-add-plan.json",
    "apps/azctl/fixtures/server-confirm.json",
    "apps/azctl/fixtures/server-status.json",
    "apps/azctl/fixtures/vswitch-set-plan.json",
    "apps/azctl/resources/de.ftl",
    "apps/azctl/resources/en.ftl",
    "apps/azctl/src/actions.rs",
    "apps/azctl/src/finance.rs",
    "apps/azctl/src/forms.rs",
    "apps/azctl/src/ids.rs",
    "apps/azctl/src/lib.rs",
    "apps/azctl/src/model.rs",
    "apps/azctl/src/netops.rs",
    "apps/azctl/src/pages.rs",
    "apps/azctl/src/setup/secrets.rs",
    "apps/azctl/src/tests/actions_tests.rs",
    "apps/azctl/src/tests/coverage_tests.rs",
    "apps/azctl/src/tests/l10n_tests.rs",
    "apps/azctl/src/tests/model_tests.rs",
    "apps/azctl/src/tests/netops_tests.rs",
    "apps/azctl/src/tests/pages_tests.rs",
    "apps/azctl/src/tests/setup_secrets_tests.rs",
    "apps/azctl/src/tests/ui_tests.rs",
    "apps/azctl/src/view.rs",
    "iso/NEXT.md",
    "iso/PLAN.md",
    "iso/README.md",
    "iso/STATUS.md",
    "iso/crates/azctl/src/ctl/acme.rs",
    "iso/crates/azctl/src/ctl/bookkeeping_tests.rs",
    "iso/crates/azctl/src/ctl/cert.rs",
    "iso/crates/azctl/src/ctl/config.rs",
    "iso/crates/azctl/src/ctl/control.rs",
    "iso/crates/azctl/src/ctl/failover.rs",
    "iso/crates/azctl/src/ctl/finance.rs",
    "iso/crates/azctl/src/ctl/finance_tests.rs",
    "iso/crates/azctl/src/ctl/firewall.rs",
    "iso/crates/azctl/src/ctl/fleet.rs",
    "iso/crates/azctl/src/ctl/git_tests.rs",
    "iso/crates/azctl/src/ctl/golive.rs",
    "iso/crates/azctl/src/ctl/hetzner_dns.rs",
    "iso/crates/azctl/src/ctl/json_tests.rs",
    "iso/crates/azctl/src/ctl/mapedit_tests.rs",
    "iso/crates/azctl/src/ctl/mod.rs",
    "iso/crates/azctl/src/ctl/netops.rs",
    "iso/crates/azctl/src/ctl/offsite.rs",
    "iso/crates/azctl/src/ctl/overflow.rs",
    "iso/crates/azctl/src/ctl/profiles.rs",
    "iso/crates/azctl/src/ctl/providers.rs",
    "iso/crates/azctl/src/ctl/review_tests.rs",
    "iso/crates/azctl/src/ctl/secrets.rs",
    "iso/crates/azctl/src/ctl/setup.rs",
    "iso/crates/azctl/src/ctl/sites.rs",
    "iso/crates/azctl/src/ctl/testing/chaos.rs",
    "iso/crates/azctl/src/ctl/testing/cli.rs",
    "iso/crates/azctl/src/ctl/testing/providers.rs",
    "iso/crates/azctl/src/ctl/trial_tests.rs",
    "iso/crates/azinit/src/init/config.rs",
    "iso/crates/azinit/src/init/firewall.rs",
    "iso/crates/azinit/src/init/log.rs",
    "iso/crates/azinit/src/init/mod.rs",
    "iso/crates/azinit/src/init/net.rs",
    "iso/crates/azinit/src/init/power.rs",
    "iso/crates/azinit/src/s3d/coldexport.rs",
    "iso/crates/azinit/src/s3d/offsite.rs",
    "iso/crates/azinit/src/s3d/remote.rs",
    "iso/crates/azinit/src/util/dns.rs",
    "iso/crates/azinit/src/util/scrub.rs",
    "iso/crates/azinit/src/util/trust.rs",
    "iso/crates/azlin-proto/src/control.rs",
    "iso/crates/azlin-proto/src/hwcheck.rs",
    "iso/crates/azlin-proto/src/inventory.rs",
    "iso/crates/azlin-proto/src/netops.rs",
    "iso/crates/azlin-proto/src/node_toml.rs",
    "iso/crates/azlin-proto/src/profile.rs",
    "iso/crates/azlin-proto/src/rowsig.rs",
    "iso/crates/azlin-proto/src/tests/alerts_tests.rs",
    "iso/crates/azlin-proto/src/tests/watcher_rows_tests.rs",
    "iso/crates/azlin-tax/src/costmodel.rs",
    "iso/crates/azlin-tax/src/purchases.rs",
    "iso/crates/azlin-tax/src/tests/annual_tests.rs",
    "iso/crates/azlin-tax/src/tests/books_tests.rs",
    "iso/crates/azlin-tax/src/tests/costmodel_tests.rs",
    "iso/crates/azlin-tax/src/tests/datev_tests.rs",
    "iso/crates/azlin-tax/src/tests/export_tests.rs",
    "iso/crates/azlin-tax/src/tests/purchases_tests.rs",
    "iso/crates/azlin-tax/src/tests/yearend_tests.rs",
    "iso/docs/AZCTL-JSON.md",
    "iso/docs/AZDRIVE-INTEGRATION.md",
    "iso/docs/COMMANDS.md",
    "iso/docs/GETTING-STARTED.md",
    "iso/docs/HARDCODED.md",
    "iso/docs/OFFSITE.md",
    "iso/docs/RELEASES.md",
    "iso/docs/REVIEW-2026-10.md",
    "iso/docs/REVIEW-AZCTL-2026-10.md",
    "iso/docs/REVIEW-CONTROL-2026-10.md",
    "iso/docs/REVIEW-INIT-2026-10.md",
    "iso/docs/REVIEW-RCLUSTER-2026-10.md",
    "iso/docs/REVIEW-S3D-FRONT-2026-10.md",
    "iso/docs/RUNBOOKS.md",
    "iso/docs/STORAGE-TESTS.md",
    "iso/docs/STORE-V2-P0.md",
    "iso/docs/TAX-PLAN.md",
    "iso/docs/TESTING.md",
    "iso/fixtures/README.md",
    "iso/image/provision-rescue.sh",
    "iso/kernel/drivers.toml",
    "iso/kernel/probes/README.md",
    "iso/kernel/profiles/hcloud-x86-v3-virtio.config",
    "iso/kernel/profiles/hcloud-x86-v3-virtio.toml",
    "iso/kernel/profiles/t640-x86-v4-xfs12disk.toml",
    "iso/schema/control.sql",
    "local/azlin-local.env",
    "local/drills/cloud.sh",
    "local/e2e.sh",
    "local/mkprofile.py",
];

/// The document with a section per provider type.
const TYPES_DOC: &str = "iso/docs/PROVIDERS.md";

/// Where `word` stands in `line` (lower case) as a whole word.
fn hits(line: &str, word: &str) -> bool {
    let bytes = line.as_bytes();
    let mut from = 0;
    while let Some(at) = line.get(from..).and_then(|rest| rest.find(word)) {
        let start = from + at;
        let end = start + word.len();
        let alnum = |i: Option<&u8>| i.is_some_and(|b| b.is_ascii_alphanumeric());
        let before = start.checked_sub(1).and_then(|i| bytes.get(i));
        if !alnum(before) && !alnum(bytes.get(end)) {
            return true;
        }
        from = start + 1;
    }
    false
}

/// The names in `line`.
fn names_in(line: &str) -> Vec<&'static str> {
    let lower = line.to_ascii_lowercase();
    NAMES.iter().copied().filter(|w| hits(&lower, w)).collect()
}

/// Whether `path` is one of a type's recorded answers.
fn type_fixture(path: &str) -> bool {
    path.strip_prefix("iso/fixtures/")
        .and_then(|rest| rest.split('/').next())
        .is_some_and(|dir| TYPE_IDS.iter().any(|id| dir.starts_with(id)))
}

/// The mentions in `text` of the file `path` that are not allowed there: `path:line: names`.
fn mentions(path: &str, text: &str) -> Vec<String> {
    let mut out = Vec::new();
    // the types document: a name only under a heading of a type with a module
    let mut in_type = false;
    for (i, line) in text.lines().enumerate() {
        if path == TYPES_DOC && line.starts_with("## ") {
            in_type = TYPE_IDS.iter().any(|id| line.contains(id));
        }
        if path == TYPES_DOC && in_type {
            continue;
        }
        let found = names_in(line);
        if !found.is_empty() {
            out.push(format!("{path}:{}: {}", i + 1, found.join(", ")));
        }
    }
    out
}

/// The repository's files, as git tracks them.
fn tracked(repo: &Path) -> Vec<String> {
    let out = std::process::Command::new("git")
        .arg("-C")
        .arg(repo)
        .args(["ls-files", "-z"])
        .output()
        .expect("git ls-files");
    assert!(out.status.success(), "git ls-files: {out:?}");
    out.stdout
        .split(|b| *b == 0)
        .filter(|p| !p.is_empty())
        .map(|p| String::from_utf8_lossy(p).into_owned())
        .collect()
}

#[test]
fn a_name_is_found_as_a_whole_word_only() {
    assert!(hits("the robot api", "robot"));
    assert!(!hits("robots.txt", "robot"));
    assert!(hits("x.your-server.de/y", "your-server.de"));
    assert!(!hits("hel10", "hel1"));
    assert_eq!(names_in("Hetzner's Robot"), vec!["hetzner", "robot"]);
    assert!(names_in("a provider of type s3-compatible").is_empty());
}

#[test]
fn the_types_document_names_a_provider_only_in_its_own_section() {
    let doc = "# Provider types\n\nA provider of type manual.\n\n## hetzner-robot (Hetzner Robot)\n\nRobot's user.\n\n## manual\n\nNot Hetzner.\n";
    assert_eq!(
        mentions(TYPES_DOC, doc),
        vec![format!("{TYPES_DOC}:11: hetzner")]
    );
    assert!(type_fixture(
        "iso/fixtures/hetzner-cloud-dns/GET zones.json"
    ));
    assert!(!type_fixture("iso/fixtures/README.md"));
}

/// The rule itself: every file of the repository outside the type modules, their recorded
/// answers, planning/ and notes/ is free of provider names.
#[test]
fn no_provider_is_named_outside_its_type_s_module() {
    let repo = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../..");
    let files = tracked(&repo);
    assert!(files.len() > 500, "the repository's files: {}", files.len());
    let mut found = Vec::new();
    for path in &files {
        if KEPT.iter().any(|k| path.starts_with(k))
            || type_fixture(path)
            || PENDING.contains(&path.as_str())
        {
            continue;
        }
        // a binary file (an image, a font) is no text
        let Ok(text) = std::fs::read_to_string(repo.join(path)) else {
            continue;
        };
        found.extend(mentions(path, &text));
    }
    assert!(
        found.is_empty(),
        "{} line(s) name a provider outside its type's module (say \"a provider of type ...\" or \
         what the provider does):\n{}",
        found.len(),
        found.join("\n")
    );
}
