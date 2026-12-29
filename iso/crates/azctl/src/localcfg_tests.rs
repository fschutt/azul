//! The local environment's settings: their defaults, how the CLI's variables and a GUI's settings
//! merge, where discovery looks and in which order, and what the checks refuse.

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};

use azlin_proto::placement::{Rule, DATA_SHARDS, PARITY_SHARDS, SHARDS};

use super::*;

const K: u32 = DATA_SHARDS as u32;
const M: u32 = PARITY_SHARDS as u32;

/// A file system of the test: the files and folders it names exist, nothing else.
#[derive(Default)]
struct Fake {
    files: BTreeSet<PathBuf>,
    dirs: BTreeSet<PathBuf>,
}

impl Fake {
    fn with_files(paths: &[&str]) -> Fake {
        let mut f = Fake::default();
        for p in paths {
            f.add_file(p);
        }
        f
    }
    fn add_file(&mut self, p: &str) {
        let p = PathBuf::from(p);
        let mut d = p.parent();
        while let Some(dir) = d {
            self.dirs.insert(dir.to_path_buf());
            d = dir.parent();
        }
        self.files.insert(p);
    }
}

impl Look for Fake {
    fn is_file(&self, p: &Path) -> bool {
        self.files.contains(p)
    }
    fn is_dir(&self, p: &Path) -> bool {
        self.dirs.contains(p)
    }
    fn list(&self, p: &Path) -> Vec<PathBuf> {
        let mut v: Vec<PathBuf> = self
            .dirs
            .iter()
            .chain(self.files.iter())
            .filter(|x| x.parent() == Some(p))
            .cloned()
            .collect();
        v.sort();
        v.dedup();
        v
    }
}

/// A Mac with AzCtl built in a checkout at /src/azul-apps (an Arm machine).
fn places() -> Places {
    Places {
        exe: Some(PathBuf::from("/src/azul-apps/target/release/AzCtl")),
        repo: Some(PathBuf::from("/src/azul-apps")),
        path: vec![PathBuf::from("/usr/bin"), PathBuf::from("/home/op/bin")],
        homebrew: vec![PathBuf::from("/opt/homebrew/bin")],
        home: Some(PathBuf::from("/home/op")),
        cache: Some(PathBuf::from("/home/op/.cache/azlin/build")),
        arm: true,
    }
}

fn sources(c: &[Candidate]) -> Vec<Source> {
    c.iter().map(|c| c.source).collect()
}

// ---- defaults, JSON, variables, merging ---------------------------------------------------------

#[test]
fn the_defaults_choose_no_path_and_turn_on_what_a_start_needs() {
    let c = LocalConfig::default();
    for t in Tool::ALL {
        assert_eq!(c.paths.get(t), None, "{t:?} is found, not set");
    }
    for r in [
        Role::TokenServer,
        Role::LoadBalancer,
        Role::LocalCa,
        Role::PaymentSandbox,
    ] {
        assert!(c.services.on(r), "{r:?} runs by default");
    }
    for r in [Role::FaultProxy, Role::Relay] {
        assert!(!c.services.on(r), "{r:?} is off by default");
    }
    assert_eq!(
        c.services.port_of(Role::TokenServer),
        8081,
        "on the default base"
    );
    assert_eq!(c.vms.memory_mb, None);
}

#[test]
fn the_presets_start_from_the_defaults_table_and_a_setting_changes_one() {
    let c = LocalConfig::default();
    assert_eq!(
        c.shape(Preset::Single),
        Shape {
            servers: 1,
            disks_per_server: 3,
            k: 1,
            m: 0
        }
    );
    assert_eq!(
        c.shape(Preset::Stage0),
        Shape {
            servers: 1,
            disks_per_server: 12,
            k: K,
            m: M
        }
    );
    assert_eq!(
        c.shape(Preset::Cluster),
        Shape {
            servers: 6,
            disks_per_server: 2,
            k: K,
            m: M
        }
    );
    let mut d = LocalConfig::default();
    let eight = Shape {
        servers: 8,
        ..c.shape(Preset::Cluster)
    };
    d.shapes.insert(Preset::Cluster, eight);
    assert_eq!(d.shape(Preset::Cluster), eight);
    assert_eq!(
        d.shape(Preset::Stage0),
        c.shape(Preset::Stage0),
        "the others stay"
    );
}

#[test]
fn only_the_single_preset_runs_on_the_block_store() {
    assert_eq!(StoreKind::default(), StoreKind::V1);
    assert_eq!(Preset::Cluster.store(), StoreKind::V1);
    assert_eq!(Preset::Stage0.store(), StoreKind::V1);
    assert_eq!(Preset::Single.store(), StoreKind::Block);
}

/// A chunk is six pieces and no two of them lie on one disk. A single server needs six disks, each of two
/// servers three, each of three servers two: with one disk less the shape is refused.
#[test]
fn few_servers_get_as_many_disks_as_the_pieces_of_a_chunk_need() {
    let with = |servers, disks_per_server| {
        let shape = Shape {
            servers,
            disks_per_server,
            k: K,
            m: M,
        };
        shape.check(StoreKind::V1)
    };
    for (servers, disks) in [(1, 6), (2, 3), (3, 2)] {
        assert!(with(servers, disks).is_ok(), "{servers} servers");
        assert!(with(servers, disks - 1).is_err(), "{servers} servers");
    }
    for servers in 1..=MAX_SERVERS {
        assert!(
            with(servers, disks_for(servers)).is_ok(),
            "{servers} servers"
        );
    }
}

/// While one server is down, a chunk still has six pieces and each needs a disk of its own: with two
/// disks in each of three servers only four are left, and nothing could be written.
#[test]
fn with_one_server_down_the_others_still_have_a_disk_for_every_piece() {
    for servers in 3..=MAX_SERVERS {
        let left = (servers - 1) * disks_for(servers);
        assert!(left >= K + M, "{servers} servers: {left} disks are left");
    }
}

#[test]
fn a_config_reads_back_from_its_json_and_what_is_missing_is_the_default() {
    let mut c = LocalConfig::default();
    c.paths.azinit = Some(PathBuf::from("/opt/azlin/azinit"));
    c.services.relay.enabled = Some(true);
    c.services.token_server.port = Some(18_081);
    c.vms.memory_mb = Some(2048);
    c.shapes.insert(
        Preset::Cluster,
        Shape {
            servers: 7,
            disks_per_server: 2,
            k: K,
            m: M,
        },
    );
    let text = serde_json::to_string(&c).unwrap();
    assert_eq!(serde_json::from_str::<LocalConfig>(&text).unwrap(), c);
    assert_eq!(
        serde_json::from_str::<LocalConfig>("{}").unwrap(),
        LocalConfig::default()
    );
    let older = r#"{"paths": {"sqld": "/x/sqld"}, "a_field_of_a_newer_azctl": 1}"#;
    let o: LocalConfig = serde_json::from_str(older).unwrap();
    assert_eq!(o.paths.sqld, Some(PathBuf::from("/x/sqld")));
}

#[test]
fn the_cli_variables_fill_the_settings_they_name() {
    let vars = [
        ("AZLIN_AZINIT", "/b/azinit"),
        ("AZLIN_SQLD", "/b/sqld"),
        ("AZLIN_DEV_STATE", "/b/state"),
        ("AZLIN_DEV_PORT_BASE", "28080"),
        ("AZLIN_PAY_SANDBOX_PORT", "28784"),
        ("AZLIN_VM_MEMORY_MB", "3072"),
        ("AZLIN_VM_CPUS", "4"),
    ];
    let c = LocalConfig::from_vars(|n| {
        vars.iter()
            .find(|(k, _)| *k == n)
            .map(|(_, v)| v.to_string())
    });
    assert_eq!(c.paths.azinit, Some(PathBuf::from("/b/azinit")));
    assert_eq!(c.paths.sqld, Some(PathBuf::from("/b/sqld")));
    assert_eq!(c.paths.state_dir, Some(PathBuf::from("/b/state")));
    assert_eq!(c.services.port_base, Some(28_080));
    assert_eq!(c.services.payment_sandbox.port, Some(28_784));
    assert_eq!(c.vms.memory_mb, Some(3072));
    assert_eq!(c.vms.cpus, Some(4));
    let garbled = LocalConfig::from_vars(|n| (n == "AZLIN_VM_CPUS").then(|| "four".to_string()));
    assert_eq!(
        garbled.vms.cpus, None,
        "a number that does not read sets nothing"
    );
    assert_eq!(LocalConfig::from_vars(|_| None), LocalConfig::default());
}

#[test]
fn what_an_overlay_sets_wins_and_what_it_leaves_open_stays() {
    let mut base = LocalConfig::default();
    base.paths.sqld = Some(PathBuf::from("/base/sqld"));
    base.paths.azinit = Some(PathBuf::from("/base/azinit"));
    base.vms.cpus = Some(2);
    let mut over = LocalConfig::default();
    over.paths.azinit = Some(PathBuf::from("/over/azinit"));
    over.services.fault_proxy.enabled = Some(true);
    let m = base.overlay(&over);
    assert_eq!(m.paths.azinit, Some(PathBuf::from("/over/azinit")));
    assert_eq!(m.paths.sqld, Some(PathBuf::from("/base/sqld")));
    assert_eq!(m.vms.cpus, Some(2));
    assert!(m.services.on(Role::FaultProxy));
}

// ---- discovery --------------------------------------------------------------------------------------

#[test]
fn azinit_is_looked_for_beside_the_program_in_its_bundle_the_repo_path_and_homebrew_in_that_order()
{
    let all = Fake::default();
    let c = discover(Tool::Azinit, &places(), &all);
    assert_eq!(
        sources(&c),
        [
            Source::BesideProgram,
            Source::RepoRelease,
            Source::RepoDebug,
            Source::Path,
            Source::Path,
            Source::Homebrew,
        ]
    );
    assert!(c.iter().all(|x| !x.found), "nothing there");
    assert_eq!(
        c[1].path,
        PathBuf::from("/src/azul-apps/iso/target/release/azinit")
    );
    let mut bundled = places();
    bundled.exe = Some(PathBuf::from(
        "/Applications/AzCtl.app/Contents/MacOS/AzCtl",
    ));
    bundled.repo = None;
    let b = discover(Tool::Azinit, &bundled, &all);
    assert_eq!(b[0].source, Source::BesideProgram);
    assert_eq!(b[1].source, Source::AppBundle);
    assert_eq!(
        b[1].path,
        PathBuf::from("/Applications/AzCtl.app/Contents/Resources/azinit")
    );
}

#[test]
fn the_first_one_found_is_used_unless_a_setting_names_one() {
    let fs = Fake::with_files(&[
        "/src/azul-apps/iso/target/debug/azinit",
        "/home/op/bin/azinit",
    ]);
    let cfg = LocalConfig::default();
    let r = resolve(Tool::Azinit, &cfg, &places(), &fs).expect("found");
    assert_eq!(
        r.path,
        PathBuf::from("/src/azul-apps/iso/target/debug/azinit")
    );
    assert_eq!(r.source, Source::RepoDebug);
    let mut set = LocalConfig::default();
    set.paths.azinit = Some(PathBuf::from("/home/op/bin/azinit"));
    let r = resolve(Tool::Azinit, &set, &places(), &fs).unwrap();
    assert_eq!(
        (r.path, r.source),
        (PathBuf::from("/home/op/bin/azinit"), Source::Setting)
    );
    let mut gone = LocalConfig::default();
    gone.paths.azinit = Some(PathBuf::from("/nowhere/azinit"));
    assert_eq!(
        resolve(Tool::Azinit, &gone, &places(), &fs).unwrap_err(),
        Missing::SettingGone(Tool::Azinit, PathBuf::from("/nowhere/azinit")),
        "a chosen program that is gone is said, never silently replaced"
    );
    assert_eq!(
        resolve(Tool::Azinit, &cfg, &places(), &Fake::default()).unwrap_err(),
        Missing::NotFound(Tool::Azinit)
    );
}

#[test]
fn sqld_comes_from_path_homebrew_or_azctls_download_and_qemu_from_path_or_homebrew() {
    let c = discover(Tool::Sqld, &places(), &Fake::default());
    assert_eq!(
        sources(&c),
        [
            Source::Path,
            Source::Path,
            Source::Homebrew,
            Source::Download
        ]
    );
    assert_eq!(
        c[3].path,
        PathBuf::from("/home/op/.cache/azlin/build/sqld/sqld")
    );
    let q = discover(Tool::QemuArm, &places(), &Fake::default());
    assert_eq!(sources(&q), [Source::Path, Source::Path, Source::Homebrew]);
    assert!(q.iter().all(|x| x.path.ends_with("qemu-system-aarch64")));
    let x = discover(Tool::QemuX86, &places(), &Fake::default());
    assert!(x.iter().all(|x| x.path.ends_with("qemu-system-x86_64")));
}

#[test]
fn the_vm_image_is_a_built_image_of_this_machines_arch_first_and_its_disks_beside_it() {
    let fs = Fake::with_files(&[
        "/src/azul-apps/iso/out/images/generic-x86-v1/kernel",
        "/src/azul-apps/iso/out/images/generic-arm64-v80/kernel",
        "/src/azul-apps/iso/out/data-blank.img.zst",
    ]);
    let c = discover(Tool::VmImage, &places(), &fs);
    assert_eq!(
        c.iter().map(|x| x.path.clone()).collect::<Vec<_>>(),
        [
            PathBuf::from("/src/azul-apps/iso/out/images/generic-arm64-v80"),
            PathBuf::from("/src/azul-apps/iso/out/images/generic-x86-v1"),
        ],
        "the Arm machine's own line first"
    );
    assert!(c.iter().all(|x| x.found && x.source == Source::RepoOut));
    let d = discover(Tool::VmDisks, &places(), &fs);
    assert_eq!(d[0].path, PathBuf::from("/src/azul-apps/iso/out"));
    assert!(d[0].found);
    let mut chosen = LocalConfig::default();
    chosen.paths.vm_image = Some(PathBuf::from(
        "/src/azul-apps/iso/out/images/generic-x86-v1",
    ));
    assert_eq!(
        kernel_of(&chosen.paths.vm_image.clone().unwrap(), &fs),
        Some(PathBuf::from(
            "/src/azul-apps/iso/out/images/generic-x86-v1/kernel"
        ))
    );
    assert_eq!(
        kernel_of(
            Path::new("/src/azul-apps/iso/out/images/generic-x86-v1/kernel"),
            &fs
        ),
        Some(PathBuf::from(
            "/src/azul-apps/iso/out/images/generic-x86-v1/kernel"
        )),
        "the kernel file itself"
    );
}

#[test]
fn the_state_folder_is_the_repositorys_or_one_in_the_home_and_always_resolves() {
    let c = discover(Tool::StateDir, &places(), &Fake::default());
    assert_eq!(c[0].path, PathBuf::from("/src/azul-apps/iso/dev/state"));
    assert_eq!(c[1].path, PathBuf::from("/home/op/.local/share/azlin/dev"));
    let r = resolve(
        Tool::StateDir,
        &LocalConfig::default(),
        &places(),
        &Fake::default(),
    )
    .expect("a state folder is made when it is not there");
    assert_eq!(r.path, PathBuf::from("/src/azul-apps/iso/dev/state"));
}

// ---- checks -----------------------------------------------------------------------------------------

fn fields(p: &[Problem]) -> Vec<String> {
    p.iter().map(|p| p.field.clone()).collect()
}

#[test]
fn the_defaults_pass_every_check() {
    assert_eq!(LocalConfig::default().check(), Vec::<Problem>::new());
}

#[test]
fn a_cluster_map_shape_keeps_its_layout_and_gives_every_server_disks_for_its_pieces() {
    assert!(Shape {
        servers: 6,
        disks_per_server: 2,
        k: K,
        m: M
    }
    .check(StoreKind::V1)
    .is_ok());
    assert!(Shape {
        servers: 1,
        disks_per_server: 12,
        k: K,
        m: M
    }
    .check(StoreKind::V1)
    .is_ok());
    let other = Shape {
        servers: 3,
        disks_per_server: 2,
        k: 2,
        m: 1,
    };
    assert!(
        other.check(StoreKind::V1).is_err(),
        "the cluster map stores {K}+{M}"
    );
    // three servers hold two pieces of every chunk each, on two different disks
    assert!(Shape {
        servers: 3,
        disks_per_server: 1,
        k: K,
        m: M
    }
    .check(StoreKind::V1)
    .is_err());
    assert!(Shape {
        servers: 3,
        disks_per_server: 2,
        k: K,
        m: M
    }
    .check(StoreKind::V1)
    .is_ok());
    assert!(Shape {
        servers: 1,
        disks_per_server: 5,
        k: K,
        m: M
    }
    .check(StoreKind::V1)
    .is_err());
    assert!(Shape {
        servers: 0,
        disks_per_server: 2,
        k: K,
        m: M
    }
    .check(StoreKind::V1)
    .is_err());
    assert!(Shape {
        servers: MAX_SERVERS + 1,
        disks_per_server: 2,
        k: K,
        m: M
    }
    .check(StoreKind::V1)
    .is_err());
}

#[test]
fn a_block_store_shape_has_a_server_for_every_piece() {
    assert!(Shape {
        servers: 1,
        disks_per_server: 3,
        k: 1,
        m: 0
    }
    .check(StoreKind::Block)
    .is_ok());
    assert!(Shape {
        servers: 3,
        disks_per_server: 2,
        k: 2,
        m: 1
    }
    .check(StoreKind::Block)
    .is_ok());
    assert!(Shape {
        servers: 3,
        disks_per_server: 2,
        k: 4,
        m: 2
    }
    .check(StoreKind::Block)
    .is_err());
    assert!(Shape {
        servers: 1,
        disks_per_server: 0,
        k: 1,
        m: 0
    }
    .check(StoreKind::Block)
    .is_err());
    assert!(Shape {
        servers: 1,
        disks_per_server: 1,
        k: 0,
        m: 1
    }
    .check(StoreKind::Block)
    .is_err());
}

#[test]
fn a_bad_shape_is_a_problem_of_its_preset() {
    let mut c = LocalConfig::default();
    c.shapes.insert(
        Preset::Cluster,
        Shape {
            servers: 6,
            disks_per_server: 2,
            k: 2,
            m: 1,
        },
    );
    assert_eq!(fields(&c.check()), ["shapes.cluster"]);
}

#[test]
fn two_services_on_one_port_and_ports_out_of_range_are_problems() {
    let mut c = LocalConfig::default();
    c.services.payment_sandbox.port = Some(8081);
    let p = c.check();
    assert_eq!(fields(&p), ["services.payment_sandbox.port"], "{p:?}");
    let mut low = LocalConfig::default();
    low.services.token_server.port = Some(80);
    assert_eq!(fields(&low.check()), ["services.token_server.port"]);
    let mut node = LocalConfig::default();
    node.services.relay.enabled = Some(true);
    node.services.relay.port = Some(9001);
    assert_eq!(
        fields(&node.check()),
        ["services.relay.port"],
        "a node's port"
    );
    let mut base = LocalConfig::default();
    base.services.port_base = Some(2000);
    assert_eq!(fields(&base.check()), ["services.port_base"]);
    let mut off = LocalConfig::default();
    off.services.fault_proxy.port = Some(8081);
    assert!(
        off.check().is_empty(),
        "a service that is off holds no port"
    );
}

#[test]
fn a_chosen_program_must_be_there_and_vm_numbers_must_be_sensible() {
    let mut c = LocalConfig::default();
    c.vms.memory_mb = Some(64);
    c.vms.cpus = Some(0);
    assert_eq!(fields(&c.check()), ["vms.memory_mb", "vms.cpus"]);
    let fs = Fake::with_files(&["/b/sqld"]);
    let mut p = LocalConfig::default();
    p.paths.sqld = Some(PathBuf::from("/b/sqld"));
    p.paths.azinit = Some(PathBuf::from("/b/azinit"));
    assert_eq!(fields(&p.check_paths(&fs)), ["paths.azinit"]);
}

// ---- the cluster map's starting plan --------------------------------------------------------------

#[test]
fn one_server_places_by_the_one_server_rule_and_six_put_one_piece_on_each() {
    let one = Shape {
        servers: 1,
        disks_per_server: 12,
        k: K,
        m: M,
    };
    assert_eq!(one.rule(), Rule::ONE_SERVER);
    let six = Shape {
        servers: 6,
        disks_per_server: 2,
        k: K,
        m: M,
    };
    let r = six.rule();
    assert_eq!(
        r.max_per_server, 1,
        "six servers: one piece of a chunk each"
    );
    assert_eq!(usize::from(r.max_per_dc), SHARDS);
    let three = Shape {
        servers: 3,
        disks_per_server: 2,
        k: K,
        m: M,
    };
    assert_eq!(three.rule().max_per_server, 2);
}

#[test]
fn the_cluster_plan_lists_its_servers_and_disks_and_grows_by_a_server() {
    let shape = LocalConfig::default().shape(Preset::Cluster);
    let plan = MapPlan::of(&shape);
    assert_eq!(plan.servers.len(), 6);
    assert!(plan.servers.iter().all(|s| s.disks == 2));
    assert_eq!(plan.disks(), 12);
    assert_eq!(plan.rule, shape.rule());
    assert_eq!((plan.k, plan.m), (K, M));
    let grown = plan
        .apply(&MapChange::AddServer { disks: 2 })
        .expect("a server joins");
    assert_eq!(grown.servers.len(), 7);
    assert_eq!(grown.rule, plan.rule, "the rule stays as servers join");
    let more = grown.apply(&MapChange::AddDisk { server: 0 }).unwrap();
    assert_eq!(more.servers[0].disks, 3);
    assert!(more.apply(&MapChange::AddDisk { server: 99 }).is_err());
}

/// AzDrive, which Open AzDrive starts, is a program of the settings: an installed app, then a
/// build in the azul checkout beside this one, then PATH.
#[test]
fn azdrive_is_found_as_an_installed_app_or_in_the_azul_checkout() {
    let app = "/Applications/AzDrive.app/Contents/MacOS/AzDrive";
    let built = "/src/azul/target/release/AzDrive";
    let found = discover(Tool::AzDrive, &places(), &Fake::with_files(&[app, built]));
    let paths: Vec<String> = found
        .iter()
        .filter(|c| c.found)
        .map(|c| c.path.display().to_string())
        .collect();
    assert_eq!(paths, vec![app.to_string(), built.to_string()]);
    let r = resolve(
        Tool::AzDrive,
        &LocalConfig::default(),
        &places(),
        &Fake::with_files(&[built]),
    )
    .expect("the checkout's build");
    assert_eq!(r.path, PathBuf::from(built));
    assert_eq!(Tool::AzDrive.key(), "azdrive");
}

/// Node.js and wrangler only ran `secrets push`, which sends the secrets through Cloudflare's API
/// now: a setting for them would ask for programs nothing starts.
#[test]
fn the_local_settings_ask_for_no_program_nothing_starts() {
    let keys: Vec<&str> = Tool::ALL.iter().map(|t| t.key()).collect();
    for gone in ["node", "wrangler"] {
        assert!(!keys.contains(&gone), "{gone}: {keys:?}");
    }
    // a settings file from before, naming them, still reads
    let old: LocalConfig = serde_json::from_str(
        r#"{"paths": {"node": "/usr/local/bin/node", "wrangler": "/x/wrangler"}}"#,
    )
    .expect("old settings read");
    assert_eq!(old, LocalConfig::default());
}

// ---- the stack's databases and its parts beside the services ----------------------------------

/// A shipped AzCtl needs no sqld: the stack's databases are AzCtl's own stand-in for Turso,
/// keeping their data on disk so it survives a restart. sqld stays a choice, closest to Turso.
#[test]
fn the_stacks_databases_are_built_in_on_disk_unless_a_setting_says_sqld_or_memory() {
    let c = LocalConfig::default();
    assert_eq!(c.db.engine(), DbEngine::Builtin);
    assert_eq!(c.db.storage(), DbStorage::Disk);
    let mut s = LocalConfig::default();
    s.db.engine = Some(DbEngine::Sqld);
    s.db.storage = Some(DbStorage::Memory);
    assert_eq!(s.db.engine(), DbEngine::Sqld);
    assert_eq!(s.db.storage(), DbStorage::Memory);
    assert_eq!(DbEngine::parse(" SQLD "), Some(DbEngine::Sqld));
    assert_eq!(DbEngine::parse("builtin"), Some(DbEngine::Builtin));
    assert_eq!(DbEngine::parse("postgres"), None);
    assert_eq!(DbEngine::Builtin.name(), "builtin");
}

#[test]
fn the_stacks_parts_beside_the_services_run_by_default_and_the_token_server_is_native() {
    let c = LocalConfig::default();
    assert!(c.stack.apps_db_on());
    assert!(c.stack.watcher_on());
    assert!(c.stack.meet_on());
    assert!(
        !c.stack.token_worker(),
        "azctl's own token server starts at once"
    );
}

#[test]
fn the_database_and_the_stacks_parts_read_back_from_json_and_overlay() {
    let mut c = LocalConfig::default();
    c.db.engine = Some(DbEngine::Sqld);
    c.db.storage = Some(DbStorage::Memory);
    c.stack.meet = Some(false);
    c.stack.token_worker = Some(true);
    let text = serde_json::to_string(&c).unwrap();
    assert!(
        text.contains("\"sqld\"") && text.contains("\"memory\""),
        "{text}"
    );
    assert_eq!(serde_json::from_str::<LocalConfig>(&text).unwrap(), c);
    let m = LocalConfig::default().overlay(&c);
    assert_eq!(m.db, c.db);
    assert_eq!(m.stack, c.stack);
    let kept = c.overlay(&LocalConfig::default());
    assert_eq!(kept.db, c.db, "an overlay that leaves them open keeps them");
    assert_eq!(kept.stack, c.stack);
}

#[test]
fn the_cli_variables_choose_the_database_engine_and_its_storage() {
    let vars = [("AZLIN_DEV_DB", "sqld"), ("AZLIN_DEV_DB_MEMORY", "1")];
    let c = LocalConfig::from_vars(|n| {
        vars.iter()
            .find(|(k, _)| *k == n)
            .map(|(_, v)| v.to_string())
    });
    assert_eq!(c.db.engine, Some(DbEngine::Sqld));
    assert_eq!(c.db.storage, Some(DbStorage::Memory));
    let unknown = LocalConfig::from_vars(|n| (n == "AZLIN_DEV_DB").then(|| "oracle".to_string()));
    assert_eq!(
        unknown.db.engine, None,
        "a word that does not read sets nothing"
    );
}

/// The apps' database, the watcher, AzMeet's server and the test webhook keep their distance to
/// the port base like every other port, so a second stack on another base clashes with nothing.
#[test]
fn the_stacks_own_ports_keep_their_distance_to_the_base() {
    assert_eq!(on_base(DEFAULT_PORT_BASE, APPS_DB_PORT), 8082);
    assert_eq!(on_base(18_080, APPS_DB_PORT), 18_082);
    assert_eq!(on_base(18_080, WATCHER_PORT), 18_783);
    assert_eq!(on_base(18_080, MEET_PORT), 18_790);
    assert_eq!(on_base(18_080, HOOK_PORT), 18_799);
}

#[test]
fn a_service_on_a_port_the_stack_keeps_for_its_own_parts_is_a_problem() {
    for (port, what) in [
        (8082, "apps"),
        (8783, "watcher"),
        (8790, "AzMeet"),
        (8799, "webhook"),
    ] {
        let mut c = LocalConfig::default();
        c.services.payment_sandbox.port = Some(port);
        let p = c.check();
        assert_eq!(
            fields(&p),
            ["services.payment_sandbox.port"],
            "{port}: {p:?}"
        );
        assert!(p[0].message.contains(what), "{port}: {}", p[0].message);
    }
    let mut off = LocalConfig::default();
    off.stack.meet = Some(false);
    off.services.payment_sandbox.port = Some(8790);
    assert!(off.check().is_empty(), "a part that is off holds no port");
}
