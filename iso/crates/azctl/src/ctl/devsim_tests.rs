//! The local environment as a model of the storage (`ctl/devsim.rs`): what each preset starts and
//! how large it is, the refusal of one this machine cannot hold, the flags beside a preset. No
//! process starts and no node is asked: the checks take the machine's memory as a number.

use super::*;
use crate::ctl::dev::{block_layout, DevJson, DevNode};
use crate::localcfg::{LocalConfig, Shape};

/// Whether `preset` with the default shapes fits a machine of `total_mb`.
fn preset_fit(preset: Preset, vms: bool, total_mb: Option<u64>) -> Fit {
    preset_fit_in(&LocalConfig::default(), preset, vms, total_mb)
}

/// The owner's Mac: 8 GB.
const MAC_8GB: Option<u64> = Some(8192);
/// The owner's Linux PC: 16 GB as /proc/meminfo counts it (the kernel keeps a little).
const LINUX_16GB: Option<u64> = Some(15_872);

#[test]
fn the_three_presets_start_one_node_stage_0_and_six_servers_of_the_cluster_map() {
    let single = Preset::Single.plan();
    assert_eq!(
        (
            single.nodes,
            single.layout.as_str(),
            single.disks_per_node,
            single.store
        ),
        (1, "1+0", 3, StoreKind::Block)
    );
    let stage0 = Preset::Stage0.plan();
    assert_eq!(
        (
            stage0.nodes,
            stage0.layout.as_str(),
            stage0.disks_per_node,
            stage0.store
        ),
        (1, "4+2", 12, StoreKind::V1),
        "one server, 4+2 across its twelve disks, as the T640 runs it"
    );
    let cluster = Preset::Cluster.plan();
    assert_eq!(
        (
            cluster.nodes,
            cluster.layout.as_str(),
            cluster.disks_per_node,
            cluster.store
        ),
        (6, "4+2", 2, StoreKind::V1),
        "six servers on the cluster map, so a seventh can join it"
    );
}

#[test]
fn a_preset_starts_from_the_shape_the_settings_give_it() {
    let mut cfg = LocalConfig::default();
    cfg.shapes.insert(
        Preset::Cluster,
        Shape {
            servers: 8,
            disks_per_server: 3,
            k: 4,
            m: 2,
        },
    );
    let c = up_choice_in(&cfg, Some("cluster"), None, None, None).unwrap();
    assert_eq!(
        (c.nodes, c.layout.as_str(), c.disks_per_node),
        (8, "4+2", 3)
    );
    assert_eq!(c.store, StoreKind::V1);
    assert_eq!(Preset::Cluster.plan_in(&cfg).nodes, 8);
    let f = preset_fit_in(&cfg, Preset::Cluster, false, LINUX_16GB);
    assert_eq!(f.need_mb, 8 * PROCESS_NODE_MB + SERVICES_MB);
    assert_eq!(
        preset_fits_in(&cfg, false, LINUX_16GB)
            .iter()
            .find(|p| p.plan.preset == Preset::Cluster)
            .map(|p| p.plan.nodes),
        Some(8)
    );
}

#[test]
fn a_shape_the_store_cannot_run_is_refused_before_anything_starts() {
    let mut cfg = LocalConfig::default();
    cfg.shapes.insert(
        Preset::Cluster,
        Shape {
            servers: 3,
            disks_per_server: 1,
            k: 4,
            m: 2,
        },
    );
    let e = up_choice_in(&cfg, Some("cluster"), None, None, None).unwrap_err();
    assert!(e.to_string().contains("at least 2 disks"), "{e}");
}

#[test]
fn the_first_map_of_the_cluster_lists_every_server_with_its_disks_and_one_piece_each() {
    let shape = LocalConfig::default().shape(Preset::Cluster);
    let servers: Vec<(Server, Vec<String>)> = (1..=6)
        .map(|id| {
            (
                server(id, 0),
                vec![format!("tag-{id}-a"), format!("tag-{id}-b")],
            )
        })
        .collect();
    let root = fixture::root().id();
    let m = first_map_of(
        "eu1",
        &[DEV_DC],
        root,
        shape.rule(),
        1_700_000_000,
        64,
        servers,
    )
    .unwrap();
    m.validate().expect("a map nodes take");
    assert_eq!(m.epoch, 1);
    assert_eq!(m.servers.len(), 6);
    assert_eq!(m.disks.len(), 12);
    assert!(m.disks.iter().all(|d| d.state == DiskState::In));
    assert_eq!(
        m.rule().max_per_server,
        1,
        "one piece of a chunk per server"
    );
    assert_eq!(
        (m.root, m.voters),
        (root, VoterCount::Three),
        "of six servers: more than three vote only when the operator says so"
    );
    assert!(m
        .servers
        .iter()
        .all(|s| m.dc(s.dc).is_some_and(|d| d.name == DEV_DC)));
    let one = vec![(server(1, 0), (0..12).map(|i| format!("t{i}")).collect())];
    let rule = Rule::ONE_SERVER;
    let s0 = first_map_of("eu1", &[DEV_DC], root, rule, 1_700_000_000, 64, one).unwrap();
    assert_eq!(
        (s0.servers.len(), s0.disks.len(), s0.rule(), s0.voters),
        (1, 12, rule, VoterCount::One),
        "stage 0"
    );
}

/// The two shapes in which `azctl test native` kills servers differ only here: with one datacenter for each
/// server no other server may take over the pieces of a missing one at once.
#[test]
fn three_names_put_each_of_three_servers_into_a_datacenter_of_its_own() {
    let servers: Vec<(Server, Vec<String>)> = (1..=3)
        .map(|id| {
            (
                server(id, 0),
                (0..3).map(|i| format!("t{id}-{i}")).collect(),
            )
        })
        .collect();
    let root = fixture::root().id();
    let rule = Rule::THREE_DCS_ONE_SERVER;
    let names = ["dev1", "dev2", "dev3"];
    let m = first_map_of("eu1", &names, root, rule, 1_700_000_000, 64, servers).unwrap();
    m.validate().expect("a map nodes take");
    let of = |s: &Server| m.dc(s.dc).map(|d| d.name.clone()).unwrap_or_default();
    assert_eq!(m.servers.iter().map(of).collect::<Vec<_>>(), names);
    assert_eq!(m.rule(), rule);
    assert!(first_map_of("eu1", &[], root, rule, 1_700_000_000, 64, vec![]).is_err());
}

#[test]
fn each_preset_sizes_its_vms_and_its_disks() {
    assert_eq!(Preset::Single.plan().vm_memory_mb, 1024);
    assert_eq!(
        Preset::Stage0.plan().vm_memory_mb,
        2560,
        "a heal under load needs about 2 GiB: at 1.5 GB it was OOM-killed"
    );
    assert_eq!(Preset::Cluster.plan().vm_memory_mb, 1024);
    for p in Preset::ALL {
        assert_eq!(p.plan().disk_bytes, PRESET_DISK_BYTES.get(), "{p:?}");
    }
}

#[test]
fn every_preset_is_a_layout_dev_up_takes() {
    let layout = |name: &str| {
        let c = up_choice(Some(name), None, None, None).unwrap();
        block_layout(&up_opts(&c, true, None)).unwrap()
    };
    assert_eq!(layout("single"), (1, 0, 1, false), "a block of one slot");
    assert_eq!(
        layout("stage0"),
        (1, 0, 1, true),
        "stage 0: the map places 4+2"
    );
    assert_eq!(
        layout("cluster"),
        (6, 0, 6, true),
        "six servers of the cluster map: one group from the start, the map places 4+2"
    );
}

#[test]
fn a_preset_is_named_by_its_word_and_nothing_else() {
    for p in Preset::ALL {
        assert_eq!(Preset::parse(p.name()), Some(p));
    }
    assert_eq!(Preset::parse(" Stage0 "), Some(Preset::Stage0));
    assert_eq!(Preset::parse("custom"), None);
    assert_eq!(Preset::parse(""), None);
}

#[test]
fn the_cluster_of_vms_is_refused_on_an_8_gb_machine_with_the_reason() {
    let f = preset_fit(Preset::Cluster, true, MAC_8GB);
    assert!(!f.fits);
    let why = f.reason.clone().unwrap_or_default();
    assert!(
        why.starts_with("too little RAM: cluster needs about 6 GB for its VMs"),
        "{why}"
    );
    assert!(why.contains("this machine has 8 GB"), "{why}");
    assert!(
        !why.contains("Linux PC"),
        "no advice about one setup: {why}"
    );
    assert!(!why.contains('`'), "the reason names no command: {why}");
}

#[test]
fn single_and_stage_0_fit_an_8_gb_machine_and_the_cluster_fits_16_gb() {
    assert!(preset_fit(Preset::Single, true, MAC_8GB).fits);
    assert!(preset_fit(Preset::Stage0, true, MAC_8GB).fits);
    let f = preset_fit(Preset::Cluster, true, LINUX_16GB);
    assert!(f.fits, "{:?}", f.reason);
    assert!(f.reason.is_none());
}

#[test]
fn as_processes_every_preset_fits_an_8_gb_machine() {
    for p in Preset::ALL {
        let f = preset_fit(p, false, MAC_8GB);
        assert!(f.fits, "{p:?}: {:?}", f.reason);
    }
}

#[test]
fn the_need_counts_qemu_and_the_local_services_beside_the_guests() {
    let f = preset_fit(Preset::Cluster, true, LINUX_16GB);
    assert_eq!(f.nodes_mb, 6 * 1024, "the guests: what the reason names");
    assert_eq!(f.need_mb, 6 * (1024 + QEMU_OVERHEAD_MB) + SERVICES_MB);
    assert_eq!(f.budget_mb, Some(15_872 - SYSTEM_RESERVE_MB));
    let p = preset_fit(Preset::Cluster, false, LINUX_16GB);
    assert_eq!(p.need_mb, 6 * PROCESS_NODE_MB + SERVICES_MB);
}

#[test]
fn a_machine_whose_memory_cannot_be_read_is_not_refused() {
    let f = preset_fit(Preset::Cluster, true, None);
    assert!(f.fits, "nothing to check against");
    assert!(f.total_mb.is_none() && f.budget_mb.is_none());
}

#[test]
fn one_more_server_counts_what_runs_already() {
    // stage 0 runs as a VM: one more server of 2.5 GB does not fit 8 GB beside it
    let running = env_need_mb(1, true, 2560);
    let f = add_fit("one more server", running, true, 2560, MAC_8GB);
    assert!(!f.fits);
    let why = f.reason.clone().unwrap_or_default();
    assert!(
        why.starts_with("too little RAM: one more server needs about 2.5 GB for its VM "),
        "{why}"
    );
    assert_eq!(f.need_mb, running + 2560 + QEMU_OVERHEAD_MB);
    assert!(add_fit("one more server", running, true, 2560, LINUX_16GB).fits);
    // as processes it is a few hundred MB
    let running = env_need_mb(1, false, 0);
    assert!(add_fit("one more server", running, false, 0, MAC_8GB).fits);
}

#[test]
fn the_machines_memory_reads_from_proc_meminfo() {
    assert_eq!(
        meminfo_mb("MemTotal:       16253180 kB\nMemFree:          812300 kB\n"),
        Some(15_872)
    );
    assert_eq!(meminfo_mb("MemFree: 1 kB\n"), None);
}

#[test]
fn gigabytes_are_written_with_one_decimal_at_most() {
    assert_eq!(gb(6144), "6");
    assert_eq!(gb(7556), "7.4");
    assert_eq!(gb(2560), "2.5");
    assert_eq!(gb(8192), "8");
    assert_eq!(gb(0), "0");
}

#[test]
fn a_preset_takes_no_nodes_layout_or_disks_beside_it() {
    assert!(up_choice(Some("cluster"), Some(3), None, None).is_err());
    assert!(up_choice(Some("cluster"), None, Some("2+1"), None).is_err());
    assert!(up_choice(Some("stage0"), None, None, Some(4)).is_err());
    let e = up_choice(Some("big"), None, None, None)
        .err()
        .map(|e| e.to_string())
        .unwrap_or_default();
    assert!(e.contains("single, stage0, cluster"), "{e}");
}

#[test]
fn without_a_preset_a_start_is_servers_of_the_cluster_map() {
    let start = |nodes, layout, disks| {
        let c = up_choice(None, nodes, layout, disks).unwrap();
        assert_eq!(
            c.sizing,
            Sizing::default(),
            "nothing sized, nothing hot-plugged"
        );
        (c.nodes, c.layout, c.disks_per_node, c.store)
    };
    let map = |nodes, disks| (nodes, "4+2".to_string(), disks, StoreKind::V1);
    assert_eq!(start(None, None, None), map(3, 3), "one of three may fail");
    assert_eq!(start(None, Some("4+2"), None), map(3, 3));
    assert_eq!(start(Some(1), Some("4+2"), Some(12)), map(1, 12));
    // a layout that the map does not have is asked for by its name, and then it is a block
    let block = |nodes, layout: &str| (nodes, layout.to_string(), 2, StoreKind::Block);
    assert_eq!(start(None, Some("2+1"), None), block(0, "2+1"));
    assert_eq!(start(Some(3), Some("2+1"), None), block(3, "2+1"));
    assert!(up_choice(None, None, Some("two"), None).is_err());
}

/// The number of servers alone is enough: with the disks that `dev up` chooses for it, `dev up` takes it.
#[test]
fn every_number_of_servers_gets_the_disks_that_the_map_needs() {
    for servers in 1..=crate::localcfg::MAX_SERVERS {
        let c = up_choice(None, Some(servers), None, None).unwrap();
        let started = block_layout(&up_opts(&c, true, None)).unwrap();
        assert_eq!(started, (servers, 0, servers, true), "{servers} servers");
    }
}

#[test]
fn a_preset_records_its_name_its_memory_its_disk_size_and_hot_plugging() {
    let c = up_choice(Some("stage0"), None, None, None).unwrap();
    assert_eq!(c.sizing.preset, Some(Preset::Stage0));
    assert_eq!(c.sizing.vm_memory_mb, Some(2560));
    assert_eq!(c.sizing.disk_bytes, Some(PRESET_DISK_BYTES.get()));
    assert!(
        c.sizing.hotplug,
        "a preset's VMs take a new disk while they run"
    );
}

#[test]
fn the_vms_memory_is_the_variable_then_the_presets_then_the_layouts_default() {
    assert_eq!(effective_vm_memory_mb(Some(768), Some(2560), 12), 768);
    assert_eq!(effective_vm_memory_mb(None, Some(1024), 12), 1024);
    assert_eq!(effective_vm_memory_mb(None, None, 12), 2560);
    assert_eq!(effective_vm_memory_mb(None, None, 2), 1024);
}

#[test]
fn an_environment_knows_its_store_and_one_from_before_the_field_tells_it_by_its_shape() {
    let node = DevNode::default;
    let mut d = DevJson {
        layout: "4+2".into(),
        nodes: vec![node()],
        ..Default::default()
    };
    assert_eq!(
        d.store_kind(),
        StoreKind::V1,
        "one node with a larger layout is stage 0"
    );
    d.layout = "1+0".into();
    assert_eq!(d.store_kind(), StoreKind::Block);
    let mut grown = DevJson {
        layout: "4+2".into(),
        nodes: vec![node(), node()],
        store: "v1".into(),
        ..Default::default()
    };
    assert_eq!(
        grown.store_kind(),
        StoreKind::V1,
        "a server added to stage 0 keeps it v1"
    );
    grown.store = "block".into();
    assert_eq!(grown.store_kind(), StoreKind::Block);
}

#[test]
fn the_plan_of_a_preset_names_it_and_the_memory_it_needs() {
    let c = up_choice(Some("cluster"), None, None, None).unwrap();
    let opts = up_opts(&c, false, None);
    let f = preset_fit(Preset::Cluster, true, MAC_8GB);
    let a = crate::ctl::devenv::up_plan_sized(&opts, &c.sizing, &f, false, None).unwrap();
    assert!(a.summary.contains("cluster"), "{}", a.summary);
    assert!(
        a.steps.iter().any(|s| s.contains("memory")),
        "{:?}",
        a.steps
    );
    assert!(
        a.warnings.iter().any(|w| w.contains("too little RAM")),
        "a plan that would not fit says so: {:?}",
        a.warnings
    );
    assert_eq!(a.details["preset"], "cluster");
    let fits = preset_fit(Preset::Cluster, true, LINUX_16GB);
    let a = crate::ctl::devenv::up_plan_sized(&opts, &c.sizing, &fits, false, None).unwrap();
    assert!(a.warnings.is_empty(), "{:?}", a.warnings);
}

// ---- add storage while running ------------------------------------------------------------------

use std::path::{Path, PathBuf};

use azlin_proto::placement::fixture;
use azlin_proto::placement::map::{ClusterMap, DcId, Disk, DiskState, Rule, Server, VoterCount};

use crate::ctl::out::kind_of;

/// A running environment of one node `n1` in `mode` (`processes` | `vms`) on `store`.
fn running(mode: &str, store: &str, hotplug: bool) -> DevJson {
    DevJson {
        mode: mode.into(),
        layout: "4+2".into(),
        store: store.into(),
        hotplug,
        disks_per_node: 12,
        nodes: vec![DevNode {
            id: 1,
            name: "n1".into(),
            dir: "/dev-state/nodes/n1".into(),
            ..Default::default()
        }],
        ..Default::default()
    }
}

fn server(id: u32, dc: DcId) -> Server {
    Server {
        name: format!("n{id}"),
        cluster_addr: format!("127.0.0.1:{}", 17_000 + id),
        ..fixture::server(id, dc)
    }
}

/// Stage 0's first map: server 1 with `disks` disks in, tagged `tag-<i>`.
fn stage0_map(disks: u32) -> ClusterMap {
    let mut m = fixture::first("eu1", Rule::ONE_SERVER, 1_700_000_000);
    let dc = crate::ctl::map::ensure_dc(&mut m, "dev1", "dev");
    m.servers.push(server(1, dc));
    for i in 0..disks {
        let id = m.next_disk_id();
        m.disks.push(Disk {
            id,
            server: 1,
            tag: format!("tag-{i}"),
            capacity_gb: 16_000,
            state: DiskState::In,
            weight_milli: 1000,
        });
    }
    m
}

#[test]
fn a_vm_takes_a_blank_disk_in_its_next_bay_through_its_monitor() {
    let p = disk_add_plan(&running("vms", "v1", true), "n1", None, 12, &[]).unwrap();
    assert_eq!(p.bay, 12);
    assert_eq!(p.label, "azlin-data12");
    assert_eq!(p.serial.as_deref(), Some("azlin-blank12"));
    assert_eq!(p.size_bytes, Some(NEW_VM_DISK_BYTES.get()));
    assert_eq!(
        p.image,
        Some(PathBuf::from("/dev-state/nodes/n1/disk12.img"))
    );
    assert_eq!(
        p.monitor,
        Some(PathBuf::from("/dev-state/nodes/n1/monitor.sock"))
    );
    assert_eq!(
        p.monitor_commands,
        vec![
            "drive_add 0 if=none,id=d12,file=/dev-state/nodes/n1/disk12.img,format=raw,cache=unsafe,discard=unmap".to_string(),
            "device_add scsi-hd,drive=d12,id=sd12,bus=scsi0.0,scsi-id=12,lun=0,serial=azlin-blank12".to_string(),
        ],
        "what local/drills/disk.sh new sends"
    );
    assert_eq!(p.dir, None);
}

#[test]
fn the_monitor_commands_name_the_drive_and_the_device_as_the_vms_own_disks_are_named() {
    let args = crate::ctl::vm::disk_args(Path::new("/x"), &[PathBuf::from("/x/disk0.img")], true);
    assert!(
        args.iter().any(|a| a.starts_with("if=none,id=d0,")),
        "{args:?}"
    );
    assert!(args.contains(&"scsi-hd,drive=d0,id=sd0,bus=scsi0.0,scsi-id=0,lun=0".to_string()));
    let p = disk_add_plan(&running("vms", "block", true), "n1", None, 1, &[]).unwrap();
    assert!(
        p.monitor_commands[1]
            .starts_with("device_add scsi-hd,drive=d1,id=sd1,bus=scsi0.0,scsi-id=1,lun=0"),
        "{:?}",
        p.monitor_commands
    );
}

#[test]
fn a_vm_started_without_the_hot_plug_controller_is_refused_with_the_reason() {
    let e = disk_add_plan(&running("vms", "v1", false), "n1", None, 12, &[]).unwrap_err();
    assert_eq!(kind_of(&e), "refused");
    assert!(e.to_string().contains("preset"), "{e}");
    assert!(!e.to_string().contains('`'), "no command in it: {e}");
}

#[test]
fn a_process_node_takes_a_new_directory_after_its_highest() {
    let dev = running("processes", "block", false);
    let labels: Vec<String> = ["azlin-data0", "azlin-data2", "azlin-data1", "ssd"]
        .iter()
        .map(|s| s.to_string())
        .collect();
    let p = disk_add_plan(&dev, "n1", None, 0, &labels).unwrap();
    assert_eq!((p.bay, p.label.as_str()), (3, "azlin-data3"));
    assert_eq!(
        p.dir,
        Some(PathBuf::from("/dev-state/nodes/n1/azlin-data3"))
    );
    assert!(p.monitor_commands.is_empty() && p.image.is_none() && p.serial.is_none());
    // an evacuated disk keeps its directory: its number is not handed out again
    let p = disk_add_plan(
        &dev,
        "n1",
        None,
        0,
        &["azlin-data0".into(), "azlin-data5".into()],
    )
    .unwrap();
    assert_eq!(p.bay, 6);
}

#[test]
fn a_directory_disk_takes_no_size_and_a_vm_disk_at_least_one_gib() {
    let e = disk_add_plan(
        &running("processes", "block", false),
        "n1",
        Some(4 << 30),
        0,
        &[],
    )
    .unwrap_err();
    assert_eq!(kind_of(&e), "usage");
    let e = disk_add_plan(&running("vms", "v1", true), "n1", Some(100 << 20), 12, &[]).unwrap_err();
    assert_eq!(kind_of(&e), "usage");
    let p = disk_add_plan(&running("vms", "v1", true), "n1", Some(8 << 30), 12, &[]).unwrap();
    assert_eq!(p.size_bytes, Some(8 << 30));
}

#[test]
fn a_disk_for_a_node_the_environment_lacks_is_not_found() {
    let e = disk_add_plan(&running("processes", "block", false), "n9", None, 0, &[]).unwrap_err();
    assert_eq!(kind_of(&e), "not_found");
    assert!(
        e.to_string().contains("n1"),
        "it names the nodes there are: {e}"
    );
}

#[test]
fn the_plan_says_how_each_store_takes_the_disk_in() {
    let block = disk_add_plan(&running("processes", "block", false), "n1", None, 0, &[]).unwrap();
    assert!(
        block.steps.iter().any(|s| s.contains("spreads")),
        "{:?}",
        block.steps
    );
    let v1 = disk_add_plan(&running("processes", "v1", false), "n1", None, 0, &[]).unwrap();
    assert!(
        v1.steps.iter().any(|s| s.contains("burns")),
        "{:?}",
        v1.steps
    );
    assert!(
        v1.steps.iter().any(|s| s.contains("map epoch")),
        "{:?}",
        v1.steps
    );
    let vm = disk_add_plan(&running("vms", "v1", true), "n1", None, 12, &[]).unwrap();
    assert!(
        vm.steps.iter().any(|s| s.contains("formats")),
        "{:?}",
        vm.steps
    );
}

#[test]
fn the_next_epoch_takes_the_new_disk_in_at_full_weight() {
    let m = stage0_map(12);
    let next = with_disk(&m, 1, "tag-new", 16_000, 1_700_000_100).unwrap();
    assert_eq!(next.epoch, m.epoch + 1);
    assert_eq!(next.prev, azlin_proto::placement::sign::map_hash(&m));
    let d = next.disks.last().unwrap();
    assert_eq!(
        (d.id, d.server, d.tag.as_str(), d.state, d.weight_milli),
        (13, 1, "tag-new", DiskState::In, 1000)
    );
    assert!(next.validate().is_ok(), "{:?}", next.validate());
    // the disk is there already, or the server is not
    assert_eq!(
        kind_of(&with_disk(&next, 1, "tag-new", 16_000, 0).unwrap_err()),
        "refused"
    );
    assert_eq!(
        kind_of(&with_disk(&m, 7, "x", 16_000, 0).unwrap_err()),
        "not_found"
    );
}

#[test]
fn a_server_joins_the_next_epoch_with_its_disks_in() {
    let m = stage0_map(12);
    let tags: Vec<String> = (0..12).map(|i| format!("s2-{i}")).collect();
    let next = with_server(
        &m,
        "dev1",
        |dc| Ok(server(2, dc)),
        &tags,
        16_000,
        1_700_000_100,
    )
    .unwrap();
    assert_eq!(next.epoch, m.epoch + 1);
    assert_eq!(next.servers.len(), 2);
    assert_eq!(
        next.dcs.len(),
        1,
        "it stands in the first server's datacenter"
    );
    assert_eq!(
        next.disks_of(2)
            .filter(|d| d.state == DiskState::In)
            .count(),
        12
    );
    assert_eq!(
        next.rule(),
        m.rule(),
        "the rule stays: a group's six shards may spread over both"
    );
    assert!(next.validate().is_ok(), "{:?}", next.validate());
    let again = with_server(&next, "dev1", |dc| Ok(server(2, dc)), &tags, 16_000, 0).unwrap_err();
    assert_eq!(kind_of(&again), "refused", "a server joins once");
}

#[test]
fn evacuating_a_v1_disk_is_the_next_epoch_with_it_draining_and_six_disks_left() {
    let m = stage0_map(12);
    let next = with_draining(&m, 1, "tag-3", 1_700_000_100).unwrap();
    assert_eq!(next.epoch, m.epoch + 1);
    let d = next.disks.iter().find(|d| d.tag == "tag-3").unwrap();
    assert_eq!(d.state, DiskState::Draining);
    let e = with_draining(&stage0_map(6), 1, "tag-0", 0).unwrap_err();
    assert_eq!(kind_of(&e), "refused");
    assert!(e.to_string().contains(&format!("{SHARDS} disks")), "{e}");
    assert_eq!(
        kind_of(&with_draining(&m, 1, "nope", 0).unwrap_err()),
        "not_found"
    );
}

#[test]
fn the_block_store_keeps_its_nodes_and_says_where_a_server_joins() {
    let e = node_add_check(&running("processes", "block", false), None).unwrap_err();
    assert_eq!(kind_of(&e), "refused");
    assert!(e.to_string().contains("stage0"), "{e}");
}

#[test]
fn one_more_server_is_refused_when_it_does_not_fit_beside_what_runs() {
    let mut dev = running("vms", "v1", true);
    dev.vm_memory_mb = Some(2560);
    let e = node_add_check(&dev, Some(8192)).unwrap_err();
    assert_eq!(kind_of(&e), "refused");
    assert!(
        e.to_string()
            .starts_with("too little RAM: one more server needs about 2.5 GB"),
        "{e}"
    );
    assert!(node_add_check(&dev, Some(15_872)).is_ok());
    assert!(node_add_check(&running("processes", "v1", false), Some(8192)).is_ok());
}

#[test]
fn an_hmp_answer_is_its_lines_without_the_prompt_the_echo_and_the_escapes() {
    use crate::ctl::vm::{hmp_answer, hmp_error};
    let cmd = "drive_add 0 if=none,id=d12,file=/x/disk12.img";
    let raw = format!("{cmd}\r\n\u{1b}[K\u{1b}[DOK\r\n(qemu) ");
    assert_eq!(hmp_answer(&raw, cmd), "OK");
    assert_eq!(hmp_error("OK"), None);
    assert_eq!(hmp_error(""), None, "device_add says nothing when it works");
    let dup = hmp_answer(
        "(qemu) device_add scsi-hd,drive=d12\r\nDuplicate ID 'sd12' for device\r\n(qemu) ",
        "device_add scsi-hd,drive=d12",
    );
    assert_eq!(
        hmp_error(&dup).as_deref(),
        Some("Duplicate ID 'sd12' for device")
    );
    assert!(hmp_error("Error: Bus 'scsi0.0' not found").is_some());
    assert!(hmp_error("unknown command: 'drive_ad'").is_some());
}

#[test]
fn a_new_disk_and_a_new_server_say_what_happens_next() {
    let block = DiskAdded {
        node: "n1".into(),
        label: "azlin-data3".into(),
        bay: 3,
        tag: None,
        size_bytes: None,
        store: StoreKind::Block,
        rebalancing: true,
        map_epoch: None,
    };
    assert!(block.summary().contains("spreads"), "{}", block.summary());
    let v1 = DiskAdded {
        tag: Some("t".into()),
        store: StoreKind::V1,
        rebalancing: false,
        map_epoch: Some(4),
        ..block
    };
    assert!(v1.summary().contains("epoch 4"), "{}", v1.summary());
    let n = NodeAdded {
        name: "server-dev1-2".into(),
        id: 2,
        dc: "dev1".into(),
        disks: 12,
        map_epoch: 5,
    };
    assert!(
        n.summary().contains("server-dev1-2") && n.summary().contains("epoch 5"),
        "{}",
        n.summary()
    );
}

#[test]
fn the_settings_new_disk_size_is_what_add_disk_gives_a_vm_and_a_directory_disk_takes_none() {
    assert_eq!(
        new_disk_size(true, None, Some(8)),
        Some(8 << 30),
        "the settings' size"
    );
    assert_eq!(
        new_disk_size(true, Some(2 << 30), Some(8)),
        Some(2 << 30),
        "the asked one wins"
    );
    assert_eq!(
        new_disk_size(true, None, None),
        None,
        "none: the library's default"
    );
    assert_eq!(
        new_disk_size(false, None, Some(8)),
        None,
        "a directory disk reports its node's size"
    );
}

#[test]
fn a_vm_is_the_profile_asked_for_else_the_settings_else_this_machines() {
    let x86 = "qemu-x86-v1-virtio";
    assert_eq!(
        crate::ctl::vm::Target::chosen(Some(x86), None)
            .unwrap()
            .name(),
        x86
    );
    let arm = crate::ctl::vm::Target::names()
        .into_iter()
        .find(|n| n.contains("arm64"))
        .unwrap();
    assert_eq!(
        crate::ctl::vm::Target::chosen(None, Some(arm))
            .unwrap()
            .name(),
        arm
    );
    assert_eq!(
        crate::ctl::vm::Target::chosen(Some(x86), Some(arm))
            .unwrap()
            .name(),
        x86
    );
    assert_eq!(
        crate::ctl::vm::Target::chosen(None, None).unwrap(),
        crate::ctl::vm::Target::native()
    );
    assert!(crate::ctl::vm::Target::chosen(None, Some("not-a-profile")).is_err());
}
