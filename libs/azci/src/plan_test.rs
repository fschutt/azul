use super::*;
use crate::scratch::Scratch;
use crate::{expr::Context, workflow::Options};
use std::path::PathBuf;

fn checkout() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../..")
}

fn catalogue() -> Catalogue {
    Catalogue::from_manifest(include_str!("../testdata/tools.json.sample"), "sample").unwrap()
}

const FLOW: &str = "jobs:
  a:
    runs-on: ubuntu-22.04
    steps:
      - run: cargo build
  b:
    needs: a
    runs-on: ubuntu-22.04
    steps:
      - run: cargo test
  c:
    runs-on: ubuntu-22.04
    steps:
      - run: git status
  m:
    runs-on: macos-15
    steps:
      - run: codesign -s - app
  w:
    runs-on: ubuntu-22.04
    steps:
      - run: apt-get install -y libssl-dev
  after_w:
    needs: w
    runs-on: ubuntu-22.04
    steps:
      - run: echo done
";

const COSTS: &str = "[meta]
runs = [1]
[seconds]
\"a\" = 100
\"b\" = 200
\"c\" = 50
\"m\" = 30
\"w\" = 10
\"after_w\" = 5
";

const NETWORK: &str = "[[node]]
arch = \"x64\"
name = \"srv\"
count = 2
cores = 8
tools = [\"cargo\", \"git\", \"bash\", \"coreutils\"]
[[node]]
name = \"mac\"
os = \"macos\"
arch = \"arm64\"
cores = 8
native = true
tools = [\"cargo\", \"git\", \"bash\", \"coreutils\"]
";

fn flow_jobs(text: &str, costs: &Costs) -> Vec<PlanJob> {
    let options = Options { root: None, facts: Context::new() };
    let workflow = workflow::read(text, "t.yml", &options).unwrap();
    let catalogue = catalogue();
    let report = check::check(&workflow, &catalogue, None);
    jobs_of(&workflow, &report, &catalogue, costs, false)
}

fn plan_of(text: &str, costs: &str, network: &str, model: &Model) -> Plan {
    let costs = Costs::parse(costs, "costs.toml").unwrap();
    let network = FakeNetwork::parse(network, "net.toml").unwrap();
    let model = Model { busy: network.busy(), ..model.clone() };
    schedule(flow_jobs(text, &costs), network.reports(), &network.pools(), &model, &costs)
}

fn index(plan: &Plan, name: &str) -> usize {
    plan.jobs.iter().position(|j| j.name == name).unwrap_or_else(|| panic!("no job {name}"))
}

/// The machines of a test for a plain command, which is one for the processor of the machine that runs the test.
fn of_here(nodes: &str) -> String {
    nodes.replace("\"x64\"", &format!("\"{}\"", arch_name(this_arch())))
}

fn node_of<'a>(plan: &'a Plan, name: &str) -> &'a str {
    let placed = plan.placed[index(plan, name)].as_ref().unwrap_or_else(|| panic!("{name} is not placed"));
    &plan.nodes[placed.node].name
}

#[test]
fn a_network_file_makes_nodes_and_counts_them() {
    let network = FakeNetwork::parse(NETWORK, "n.toml").unwrap();
    let names: Vec<&str> = network.nodes.iter().map(|n| n.name.as_str()).collect();
    assert_eq!(names, ["srv-1", "srv-2", "mac"]);
    assert_eq!(network.nodes[2].os, Os::Mac);
    assert!(network.nodes[2].native);
    assert_eq!(network.nodes[0].cores, 8);
    assert!(network.nodes[0].tools.contains("cargo"));
    assert!(network.connected());
}

#[test]
fn a_network_file_that_is_wrong_says_where() {
    for (text, part) in [
        ("", "no [[node]]"),
        ("[[node]]\narch = \"x64\"\ncores = 4\n", "has no name"),
        ("[[node]]\narch = \"x64\"\nname = \"a\"\nos = \"beos\"\n", "is not linux"),
        ("[[node]]\nname = \"a\"\narch = \"mips\"\n", "is not x64"),
        ("[[node]]\nname = \"a\"\n", "node a: it has no arch: write arch = \"x64\" or arch = \"arm64\""),
        ("[[node]]\narch = \"x64\"\nname = \"a\"\ntier = \"far\"\n", "is not own"),
        ("[[node]]\narch = \"x64\"\nname = \"a\"\nstate = \"asleep\"\n", "is not open"),
        ("[[node]]\narch = \"x64\"\nname = \"a\"\ncount = 0\n", "count must be"),
        ("[[node]]\narch = \"x64\"\nname = \"a\"\ncount = 100000\n", "count must be"),
        ("[[node]]\narch = \"x64\"\nname = \"a\"\nspeed = 0.7\n", "far too slow"),
        ("[[node]]\narch = \"x64\"\nname = \"a\"\nspeed = 1\n", "1000 is one core"),
        ("[[node]]\narch = \"x64\"\nname = \"a\"\n[[node]]\narch = \"x64\"\nname = \"a\"\n", "two nodes are called a"),
        ("[[node]]\narch = \"x64\"\nname = \"a\"\npool = \"p\"\n", "has no [pool.p]"),
        ("[[node]]\narch = \"x64\"\nname = \"a\"\npool = [\"p\"]\n", "has no [pool.p]"),
        ("[[node]]\narch = \"x64\"\nname = \"a\"\n[busy]\ng = [[0, 5]]\n", "names pool g"),
        ("[[node]]\narch = \"x64\"\nname = \"a\"\n[pool.g]\nslots = 1\n[busy]\ng = [[9, 5]]\n", "from <= to"),
        ("[[node]]\narch = \"x64\"\nname = \"a\"\n[pool.g]\nslots = 1\n[busy]\ng = [5]\n", "[from, to]"),
        ("[[node]]\narch = \"x64\"\nname = \"a\"\n[pool.g]\nslots = 1\n[busy]\ng = 3\n", "not a list"),
        ("[[node]\n", "n.toml"),
    ] {
        let why = FakeNetwork::parse(text, "n.toml").unwrap_err();
        assert!(why.contains(part), "{text:?}: {why}");
    }
}

#[test]
fn a_network_file_that_is_too_large_is_refused() {
    let big = format!("[[node]]\narch = \"x64\"\nname = \"a\"\n# {}\n", "x".repeat(LARGEST_FILE as usize));
    assert!(FakeNetwork::parse(&big, "n.toml").unwrap_err().contains("larger than"));
}

fn scratch_folder(name: &str) -> Scratch {
    let nanos = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_nanos());
    let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../target").join(format!("azci-plan-{name}-{}-{nanos}", std::process::id()));
    fs::create_dir_all(&dir).unwrap();
    Scratch::new(dir)
}

#[test]
fn a_file_over_the_limit_is_refused_by_every_reader_of_files() {
    let dir = scratch_folder("large");
    let big = dir.join("big.toml");
    fs::write(&big, vec![b'#'; 5 << 20]).unwrap();
    for why in [Costs::read(&big).unwrap_err(), FakeNetwork::read(&big).unwrap_err()] {
        assert!(why.contains("larger than 4 MiB"), "{why}");
    }
    let lanes = LaneModel::read(&big).unwrap_err();
    assert!(lanes.contains("larger than 1 MiB"), "{lanes}");
    let _ = fs::remove_dir_all(&dir);
}

#[cfg(unix)]
#[test]
fn a_pipe_and_a_device_are_refused_at_once() {
    let dir = scratch_folder("pipe");
    let pipe = dir.join("costs.fifo");
    let made = std::process::Command::new("mkfifo").arg(&pipe).status().unwrap();
    assert!(made.success());
    let began = std::time::Instant::now();
    for path in [pipe.as_path(), Path::new("/dev/zero"), Path::new("/dev/null")] {
        for why in [Costs::read(path).unwrap_err(), FakeNetwork::read(path).unwrap_err(), LaneModel::read(path).unwrap_err()] {
            assert!(why.contains("not a regular file"), "{why}");
        }
    }
    assert!(began.elapsed() < std::time::Duration::from_secs(5), "{:?}", began.elapsed());
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn a_cost_of_nine_quintillion_seconds_is_a_year_and_a_plan_keeps_within_range() {
    let costs = Costs::parse("[seconds]\n\"huge\" = 9000000000000000000\n[partial]\n\"half\" = 9223372036854775807\n[parts]\n\"huge\" = [9000000000000000000, 1, 2]\n", "c.toml").unwrap();
    assert_eq!(costs.find("huge")[0].seconds, MOST_SECONDS);
    assert_eq!(costs.find("huge")[0].parts.setup, MOST_SECONDS);
    assert_eq!(costs.find("half")[0].seconds, MOST_SECONDS);
    assert_eq!(scaled(MOST_SECONDS, 1), MOST_SECONDS * 1000);
    assert_eq!(scaled(u64::MAX, 3), u64::MAX.div_ceil(3));
    assert_eq!(scaled(10, 0), 10_000);
}

#[test]
fn no_network_is_not_connected() {
    assert!(!NoNetwork.connected());
    assert!(NoNetwork.reports().is_empty());
}

#[test]
fn the_facts_of_a_node_become_a_report() {
    let report = parse_facts("srv", "cores=16\nmemory_mb=32768\nos=linux\narch=x64\ntools=cargo,git\n").unwrap();
    assert_eq!((report.cores, report.memory_mb, report.os, report.arch), (16, 32768, Os::Linux, Arch::X64));
    assert_eq!(report.tools.len(), 2);
    assert!(parse_facts("srv", "").is_none());
    assert!(parse_facts("srv", "cores=many\nos=linux\narch=x64\n").is_none());
    // what this machine prints, it reads back
    let own = parse_facts("here", &facts_text()).unwrap();
    assert!(own.cores >= 1);
}

#[test]
fn a_node_runs_one_job_at_least() {
    let node = NodeReport::new("n", Os::Linux, Arch::X64, 2);
    assert_eq!(node.slots(4), 1);
    assert_eq!(NodeReport::new("n", Os::Linux, Arch::X64, 16).slots(4), 4);
    assert_eq!(NodeReport::new("n", Os::Linux, Arch::X64, 16).slots(0), 16);
}

#[test]
fn the_cost_model_is_found_by_name_and_by_template() {
    let costs = Costs::parse(
        "[meta]\nruns = [7]\n[seconds]\n\"AZ_E2E rust (windows-2022)\" = 100\n\"AZ_E2E c-cpp (windows-2022)\" = 200\n\
         \"AZ_E2E rust (macos-15)\" = 50\n\"Clippy\" = 30\n[parts]\n\"Clippy\" = [3, 2, 1]\n[partial]\n\"Broken\" = 9\n",
        "c.toml",
    )
    .unwrap();
    assert_eq!(costs.find("Clippy")[0].seconds, 30);
    assert_eq!(costs.find("Clippy")[0].parts, Parts { setup: 3, fetch: 2, ret: 1 });
    assert!(costs.find("Broken")[0].partial);
    assert!(costs.find("Nothing").is_empty());
    let cells = costs.find("AZ_E2E ${{ matrix.family.key }} (windows-2022)");
    let names: Vec<&str> = cells.iter().map(|h| h.name.as_str()).collect();
    assert_eq!(names, ["AZ_E2E c-cpp (windows-2022)", "AZ_E2E rust (windows-2022)"]);
    assert_eq!(costs.find("AZ_E2E ${{ a }} (${{ b }})").len(), 3);
    assert!(costs.source.contains("runs 7"));
    assert_eq!(costs.len(), 5);
}

#[test]
fn a_template_matches_only_what_it_fits() {
    let pieces = pieces_of("a ${{ x }} b ${{ y }} c");
    assert_eq!(pieces, ["a ", " b ", " c"]);
    assert!(matches_template(&pieces, "a 1 b 2 c"));
    assert!(matches_template(&pieces, "a  b  c"));
    assert!(!matches_template(&pieces, "a 1 c"));
    assert!(!matches_template(&pieces, "x 1 b 2 c"));
    assert!(!matches_template(&pieces, "a 1 b 2 d"));
    assert!(matches_template(&pieces_of("plain"), "plain"));
    assert!(!matches_template(&pieces_of("plain"), "plain!"));
    // an opening that is never closed does not crash
    assert_eq!(pieces_of("a ${{ b").len(), 2);
}

#[test]
fn a_cost_file_that_is_wrong_is_an_error() {
    assert!(Costs::parse("[seconds\n", "c.toml").is_err());
    let costs = Costs::parse("[seconds]\n\"x\" = -4\n\"y\" = \"nine\"\n[parts]\n\"y\" = [1, 2]\n", "c.toml").unwrap();
    assert!(costs.is_empty());
}

#[test]
fn savings_are_a_separate_input() {
    let costs = Costs::parse("[seconds]\n\"a\" = 100\n", "c.toml").unwrap();
    let savings = Costs::parse("[saved]\n\"a\" = 40\n", "s.toml").unwrap();
    let both = costs.with_savings(&savings);
    assert_eq!(both.saved("a"), 40);
    assert_eq!(both.saved("b"), 0);
}

#[test]
fn the_jobs_get_levels_ranks_and_costs() {
    let costs = Costs::parse(COSTS, "c.toml").unwrap();
    let jobs = flow_jobs(FLOW, &costs);
    assert_eq!(jobs.len(), 6);
    let by = |name: &str| jobs.iter().position(|j| j.name == name).unwrap();
    assert_eq!(jobs[by("a")].level, 1);
    assert_eq!(jobs[by("b")].level, 2);
    assert_eq!(jobs[by("b")].needs, [by("a")]);
    // the rank of a is its own seconds and the longest chain behind it
    assert_eq!(jobs[by("a")].rank, 300);
    assert_eq!(jobs[by("b")].rank, 200);
    assert!(jobs[by("m")].native);
    assert!(!jobs[by("w")].blocked.is_empty());
    assert!(jobs[by("a")].tools.contains("cargo"));
    let (path, seconds) = critical_path(&jobs);
    assert_eq!(path, [by("a"), by("b")]);
    assert_eq!(seconds, 300);
    assert_eq!(longest_chain(&jobs), [by("a"), by("b")]);
}

#[test]
fn a_job_without_a_known_cost_takes_the_median() {
    let costs = Costs::parse("[seconds]\n\"a\" = 10\n\"b\" = 90\n\"c\" = 50\n", "c.toml").unwrap();
    let jobs = flow_jobs(FLOW, &costs);
    let unknown = jobs.iter().find(|j| j.name == "m").unwrap();
    assert!(unknown.cost.is_none());
    assert_eq!(unknown.seconds, 50);
    let empty = flow_jobs(FLOW, &Costs::default());
    assert!(empty.iter().all(|j| j.seconds == 60));
}

#[test]
fn a_job_whose_if_is_false_is_not_in_the_plan_and_neither_is_a_job_that_needs_it() {
    // c needs b and is skipped with it, as on GitHub; d names always(), so it runs, and its need of b is dropped
    let text = "jobs:\n  a:\n    runs-on: ubuntu-22.04\n    steps:\n      - run: echo\n  b:\n    if: false\n    needs: a\n    \
                runs-on: ubuntu-22.04\n    steps:\n      - run: echo\n  c:\n    needs: b\n    runs-on: ubuntu-22.04\n    steps:\n      - run: echo\n  \
                d:\n    needs: b\n    if: always()\n    runs-on: ubuntu-22.04\n    steps:\n      - run: echo\n";
    let jobs = flow_jobs(text, &Costs::default());
    let names: Vec<&str> = jobs.iter().map(|j| j.name.as_str()).collect();
    assert_eq!(names, ["a", "d"]);
    assert!(jobs[1].needs.is_empty());
}

#[test]
fn the_jobs_go_where_they_can_run() {
    let plan = plan_of(FLOW, COSTS, NETWORK, &Model::default());
    assert_eq!(node_of(&plan, "m"), "mac");
    assert_eq!(plan.placed_count(), 4);
    // w needs apt-get, which no node has; what needs w waits for it
    assert_eq!(plan.unrunnable.len(), 1);
    assert_eq!(plan.jobs[plan.unrunnable[0].0].name, "w");
    assert!(plan.unrunnable[0].1[0].contains("apt-get"));
    assert_eq!(plan.blocked, [index(&plan, "after_w")]);
    // a, then b behind it; the tools are on the nodes, so nothing is fetched
    assert_eq!(plan.makespan_s, 300);
    assert_eq!(plan.levels(), 2);
    assert_eq!(plan.start_at_once(), 4);
}

#[test]
fn what_cannot_run_can_be_left_out() {
    let model = Model { skip_unrunnable: true, ..Model::default() };
    let plan = plan_of(FLOW, COSTS, NETWORK, &model);
    assert_eq!(plan.unrunnable.len(), 1);
    assert!(plan.blocked.is_empty());
    assert_eq!(plan.placed_count(), 5);
    assert_eq!(plan.placed[index(&plan, "after_w")].as_ref().unwrap().ready_s, 0);
}

#[test]
fn a_native_step_needs_a_node_that_allows_it() {
    let network = "[[node]]\narch = \"x64\"\nname = \"srv\"\ncores = 8\ntools = [\"cargo\", \"git\"]\n\
                   [[node]]\narch = \"x64\"\nname = \"mac\"\nos = \"macos\"\ncores = 8\n";
    let plan = plan_of(FLOW, COSTS, network, &Model::default());
    let (_, why) = plan.unrunnable.iter().find(|(i, _)| plan.jobs[*i].name == "m").unwrap();
    assert!(why.iter().any(|r| r.contains("runs natively")), "{why:?}");
}

#[test]
fn the_faster_node_wins() {
    let network = "[[node]]\narch = \"x64\"\nname = \"slow\"\ncores = 8\n[[node]]\narch = \"x64\"\nname = \"fast\"\ncores = 8\nspeed = 2000\n";
    let plan = plan_of(
        "jobs:\n  c:\n    runs-on: ubuntu-22.04\n    steps:\n      - run: echo\n",
        "[seconds]\n\"c\" = 50\n",
        network,
        &Model::default(),
    );
    assert_eq!(node_of(&plan, "c"), "fast");
    assert_eq!(plan.makespan_s, 25);
    assert!(plan.placed[0].as_ref().unwrap().why.contains("ends first"), "{}", plan.placed[0].as_ref().unwrap().why);
}

#[test]
fn the_choice_does_not_depend_on_the_order_of_the_nodes() {
    let one = "[[node]]\narch = \"x64\"\nname = \"x\"\ncores = 8\n[[node]]\narch = \"x64\"\nname = \"y\"\ncores = 8\n";
    let two = "[[node]]\narch = \"x64\"\nname = \"y\"\ncores = 8\n[[node]]\narch = \"x64\"\nname = \"x\"\ncores = 8\n";
    let text = "jobs:\n  c:\n    runs-on: ubuntu-22.04\n    steps:\n      - run: echo\n  d:\n    runs-on: ubuntu-22.04\n    steps:\n      - run: echo\n";
    let costs = "[seconds]\n\"c\" = 50\n\"d\" = 50\n";
    let a = plan_of(text, costs, one, &Model::default());
    let b = plan_of(text, costs, two, &Model::default());
    for name in ["c", "d"] {
        assert_eq!(node_of(&a, name), node_of(&b, name), "{name}");
    }
    // the same inputs again: the same plan
    let again = plan_of(text, costs, one, &Model::default());
    assert_eq!(a.summary(), again.summary());
    assert!(a.placed[0].as_ref().unwrap().why.contains("within 5 percent"), "{}", a.placed[0].as_ref().unwrap().why);
}

#[test]
fn a_network_file_that_gives_a_node_a_warm_list_is_refused_with_the_node_named() {
    let why = FakeNetwork::parse("[[node]]\narch = \"x64\"\nname = \"n\"\nwarm = [\"a\"]\n", "n.toml").unwrap_err();
    assert!(why.contains("n.toml") && why.contains("node n") && why.contains("warm is not a key of a node"), "{why}");
    assert!(why.contains("tools = [...]") && why.contains("[saved]"), "{why}");
    assert!(FakeNetwork::parse("[[node]]\narch = \"x64\"\nname = \"n\"\ntools = [\"a\"]\n", "n.toml").is_ok());
}

#[test]
fn a_node_that_holds_the_tools_wins_over_one_that_must_fetch_them() {
    let network = "[[node]]\narch = \"x64\"\nname = \"cold\"\ncores = 8\nlink_mbps = 100\n[[node]]\narch = \"x64\"\nname = \"warm\"\ncores = 8\nlink_mbps = 100\ntools = [\"cargo\"]\n";
    let text = "jobs:\n  a:\n    runs-on: ubuntu-22.04\n    steps:\n      - run: cargo build\n";
    let plan = plan_of(text, "[seconds]\n\"a\" = 20\n", network, &Model::default());
    assert_eq!(node_of(&plan, "a"), "warm");
    assert_eq!(plan.placed[0].as_ref().unwrap().warm_pct, 100);
    assert_eq!(plan.placed[0].as_ref().unwrap().tool_s, 0);
}

#[test]
fn a_tool_is_fetched_once_for_the_jobs_of_a_node() {
    let network = "[[node]]\narch = \"x64\"\nname = \"n\"\ncores = 4\nlink_mbps = 100\n";
    let text = "jobs:\n  a:\n    runs-on: ubuntu-22.04\n    steps:\n      - run: cargo build\n  b:\n    needs: a\n    runs-on: ubuntu-22.04\n    steps:\n      - run: cargo test\n";
    let plan = plan_of(text, "[seconds]\n\"a\" = 100\n\"b\" = 100\n", network, &Model::default());
    let (a, b) = (plan.placed[0].as_ref().unwrap(), plan.placed[1].as_ref().unwrap());
    // 40 MB at 100 Mbit/s is 4 s; the second job finds cargo there
    assert_eq!(a.tool_s, 4);
    assert_eq!(b.tool_s, 0);
    assert_eq!(a.tool_bytes, 40 << 20);
}

#[test]
fn the_cloud_is_for_overflow() {
    let text = "jobs:\n  c:\n    runs-on: ubuntu-22.04\n    steps:\n      - run: echo\n";
    let free = "[[node]]\narch = \"x64\"\nname = \"mine\"\ncores = 4\n[[node]]\narch = \"x64\"\nname = \"gh\"\ncores = 4\ntier = \"cloud\"\nspeed = 1500\n";
    let plan = plan_of(text, "[seconds]\n\"c\" = 400\n", free, &Model::default());
    // the cloud node is faster, but not twice as fast: the own node is free and takes it
    assert_eq!(node_of(&plan, "c"), "mine");
    let busy = "[[node]]\narch = \"x64\"\nname = \"mine\"\ncores = 4\nbusy_cores = 4\nfree_in_s = 1000\n[[node]]\narch = \"x64\"\nname = \"gh\"\ncores = 4\ntier = \"cloud\"\n";
    let plan = plan_of(text, "[seconds]\n\"c\" = 400\n", busy, &Model::default());
    assert_eq!(node_of(&plan, "c"), "gh");
    assert!(plan.placed[0].as_ref().unwrap().why.contains("overflow to the cloud"), "{}", plan.placed[0].as_ref().unwrap().why);
    assert_eq!(plan.makespan_s, 400);
    // with only the cloud, it is the only node, not overflow
    let only = "[[node]]\narch = \"x64\"\nname = \"gh\"\ncores = 4\ntier = \"cloud\"\n";
    let plan = plan_of(text, "[seconds]\n\"c\" = 400\n", only, &Model::default());
    assert!(plan.placed[0].as_ref().unwrap().why.contains("the only node"));
}

#[test]
fn a_closed_node_takes_nothing() {
    let network = "[[node]]\narch = \"x64\"\nname = \"shut\"\ncores = 4\nstate = \"closed\"\n[[node]]\narch = \"x64\"\nname = \"open\"\ncores = 4\n";
    let text = "jobs:\n  c:\n    runs-on: ubuntu-22.04\n    steps:\n      - run: echo\n";
    let plan = plan_of(text, "[seconds]\n\"c\" = 10\n", network, &Model::default());
    assert_eq!(node_of(&plan, "c"), "open");
    let none = "[[node]]\narch = \"x64\"\nname = \"shut\"\ncores = 4\nstate = \"draining\"\n";
    let plan = plan_of(text, "[seconds]\n\"c\" = 10\n", none, &Model::default());
    assert_eq!(plan.placed_count(), 0);
    assert!(plan.unrunnable[0].1[0].contains("draining"));
}

#[test]
fn a_pool_shares_its_slots_between_nodes() {
    let text = "jobs:\n  a:\n    runs-on: ubuntu-22.04\n    steps:\n      - run: echo\n  b:\n    runs-on: ubuntu-22.04\n    steps:\n      - run: echo\n  c:\n    runs-on: ubuntu-22.04\n    steps:\n      - run: echo\n";
    let costs = "[seconds]\n\"a\" = 100\n\"b\" = 100\n\"c\" = 100\n";
    let free = "[[node]]\narch = \"x64\"\nname = \"n\"\ncount = 4\ncores = 4\n";
    assert_eq!(plan_of(text, costs, free, &Model::default()).makespan_s, 100);
    let pooled = "[[node]]\narch = \"x64\"\nname = \"n\"\ncount = 4\ncores = 4\npool = \"gh\"\n[pool.gh]\nslots = 1\n";
    assert_eq!(plan_of(text, costs, pooled, &Model::default()).makespan_s, 300);
    let two = "[[node]]\narch = \"x64\"\nname = \"n\"\ncount = 4\ncores = 4\npool = \"gh\"\n[pool.gh]\nslots = 2\n";
    assert_eq!(plan_of(text, costs, two, &Model::default()).makespan_s, 200);
}

#[test]
fn a_node_with_cores_free_for_more_jobs_runs_them_side_by_side() {
    let text = "jobs:\n  a:\n    runs-on: ubuntu-22.04\n    steps:\n      - run: echo\n  b:\n    runs-on: ubuntu-22.04\n    steps:\n      - run: echo\n";
    let costs = "[seconds]\n\"a\" = 100\n\"b\" = 100\n";
    let one = "[[node]]\narch = \"x64\"\nname = \"n\"\ncores = 4\n";
    let two = "[[node]]\narch = \"x64\"\nname = \"n\"\ncores = 8\n";
    assert_eq!(plan_of(text, costs, one, &Model::default()).makespan_s, 200);
    assert_eq!(plan_of(text, costs, two, &Model::default()).makespan_s, 100);
    let model = Model { job_cores: 8, ..Model::default() };
    assert_eq!(plan_of(text, costs, two, &model).makespan_s, 200);
}

#[test]
fn setup_paid_once_per_node_is_a_switch_of_the_model() {
    let text = "jobs:\n  a:\n    runs-on: ubuntu-22.04\n    steps:\n      - run: echo\n  b:\n    needs: a\n    runs-on: ubuntu-22.04\n    steps:\n      - run: echo\n";
    let costs = "[seconds]\n\"a\" = 100\n\"b\" = 100\n[parts]\n\"a\" = [30, 0, 0]\n\"b\" = [30, 0, 0]\n";
    let network = "[[node]]\narch = \"x64\"\nname = \"n\"\ncores = 4\n";
    assert_eq!(plan_of(text, costs, network, &Model::default()).makespan_s, 200);
    let shared = Model { share_setup: true, ..Model::default() };
    // the second job finds the checkout and the toolchain there
    assert_eq!(plan_of(text, costs, network, &shared).makespan_s, 170);
}

#[test]
fn inputs_sent_early_hide_behind_the_wait() {
    let text = "jobs:\n  a:\n    runs-on: ubuntu-22.04\n    steps:\n      - run: echo\n";
    let costs = "[seconds]\n\"a\" = 100\n[parts]\n\"a\" = [0, 20, 0]\n";
    let network = "[[node]]\narch = \"x64\"\nname = \"n\"\ncores = 4\nbusy_cores = 4\nfree_in_s = 50\n";
    assert_eq!(plan_of(text, costs, network, &Model::default()).makespan_s, 150);
    let early = Model { prefetch: true, ..Model::default() };
    assert_eq!(plan_of(text, costs, network, &early).makespan_s, 130);
}

#[test]
fn a_saving_of_a_cache_takes_seconds_off_the_run() {
    let text = "jobs:\n  a:\n    runs-on: ubuntu-22.04\n    steps:\n      - run: echo\n";
    let costs = Costs::parse("[seconds]\n\"a\" = 100\n", "c.toml").unwrap();
    let savings = Costs::parse("[saved]\n\"a\" = 60\n", "s.toml").unwrap();
    let network = FakeNetwork::parse("[[node]]\narch = \"x64\"\nname = \"n\"\ncores = 4\n", "n.toml").unwrap();
    let with = costs.clone().with_savings(&savings);
    let plan = schedule(flow_jobs(text, &with), network.reports(), &network.pools(), &Model::default(), &with);
    assert_eq!(plan.makespan_s, 40);
    // a saving cannot be more than the job
    let big = Costs::parse("[saved]\n\"a\" = 9000\n", "s.toml").unwrap();
    let with = costs.with_savings(&big);
    let plan = schedule(flow_jobs(text, &with), network.reports(), &network.pools(), &Model::default(), &with);
    assert_eq!(plan.makespan_s, 0);
}

#[test]
fn a_dynamic_matrix_is_as_many_jobs_as_the_model_has_cells() {
    let text = "jobs:\n  e:\n    name: AZ_E2E ${{ matrix.family.key }} (${{ matrix.os }})\n    runs-on: ubuntu-22.04\n    strategy:\n      matrix:\n        \
                family: ${{ fromJSON(needs.x.outputs.f) }}\n    steps:\n      - run: echo\n  f:\n    needs: e\n    runs-on: ubuntu-22.04\n    steps:\n      - run: echo\n";
    let costs = Costs::parse(
        "[seconds]\n\"AZ_E2E rust (ubuntu-22.04)\" = 100\n\"AZ_E2E c (ubuntu-22.04)\" = 200\n\"AZ_E2E rust (macos-15)\" = 7\n\"f\" = 10\n",
        "c.toml",
    )
    .unwrap();
    let jobs = flow_jobs(text, &costs);
    let names: Vec<&str> = jobs.iter().map(|j| j.name.as_str()).collect();
    // the matrix has no axis that is known: one job in the file, and the cells of the run in the plan
    assert_eq!(names.len(), 4, "{names:?}");
    assert!(names.contains(&"AZ_E2E rust (macos-15)"), "{names:?}");
    let f = jobs.iter().find(|j| j.name == "f").unwrap();
    assert_eq!(f.needs.len(), 3);
}

#[test]
fn the_cells_of_a_partly_known_matrix_take_each_their_own_jobs_of_the_model() {
    let text = "jobs:\n  e:\n    name: AZ_E2E ${{ matrix.family.key }} (${{ matrix.os }})\n    runs-on: ubuntu-22.04\n    strategy:\n      matrix:\n        os: [ubuntu-22.04, macos-15]\n        \
                family: ${{ fromJSON(needs.x.outputs.f) }}\n    steps:\n      - run: echo\n";
    let costs = Costs::parse(
        "[meta]\nreplay = true\n[seconds]\n\"AZ_E2E rust (ubuntu-22.04)\" = 100\n\"AZ_E2E c (ubuntu-22.04)\" = 200\n\"AZ_E2E rust (macos-15)\" = 7\n",
        "c.toml",
    )
    .unwrap();
    let jobs = flow_jobs(text, &costs);
    let mut names: Vec<&str> = jobs.iter().map(|j| j.name.as_str()).collect();
    names.sort();
    // three jobs ran: each is in the plan once, not once for each cell of the matrix that fits it
    assert_eq!(names, ["AZ_E2E c (ubuntu-22.04)", "AZ_E2E rust (macos-15)", "AZ_E2E rust (ubuntu-22.04)"]);
}

#[test]
fn a_job_of_the_model_belongs_to_the_template_that_fits_it_best() {
    let text = "jobs:\n  generic:\n    name: ${{ matrix.label }}\n    runs-on: ubuntu-22.04\n    strategy:\n      matrix:\n        label: ${{ fromJSON(needs.x.outputs.f) }}\n    steps:\n      - run: echo\n  \
                specific:\n    name: Apps (${{ matrix.name }})\n    runs-on: ubuntu-22.04\n    strategy:\n      matrix:\n        name: ${{ fromJSON(needs.x.outputs.g) }}\n    steps:\n      - run: echo\n";
    let costs = Costs::parse("[seconds]\n\"Apps (a)\" = 10\n\"Apps (b)\" = 20\n\"other\" = 30\n", "c.toml").unwrap();
    let jobs = flow_jobs(text, &costs);
    let named = |name: &str| jobs.iter().filter(|j| j.name == name).count();
    assert_eq!((named("Apps (a)"), named("Apps (b)"), named("other")), (1, 1, 1));
    assert_eq!(jobs.len(), 3);
}

#[test]
fn a_cycle_of_needs_is_blocked_not_a_hang() {
    let text = "jobs:\n  a:\n    needs: b\n    runs-on: ubuntu-22.04\n    steps:\n      - run: echo\n  b:\n    needs: a\n    runs-on: ubuntu-22.04\n    steps:\n      - run: echo\n  c:\n    runs-on: ubuntu-22.04\n    steps:\n      - run: echo\n";
    let plan = plan_of(text, "[seconds]\n\"a\" = 1\n\"b\" = 1\n\"c\" = 1\n", "[[node]]\narch = \"x64\"\nname = \"n\"\ncores = 4\n", &Model::default());
    assert_eq!(plan.placed_count(), 1);
    assert_eq!(plan.unrunnable.len(), 2);
    assert!(plan.unrunnable[0].1[0].contains("cycle"));
}

#[test]
fn the_numbers_helpers_read_well() {
    assert_eq!(duration(0), "0 s");
    assert_eq!(duration(42), "42 s");
    assert_eq!(duration(84), "1 min 24 s");
    assert_eq!(duration(540), "9 min");
    assert_eq!(duration(7500), "2 h 05 min");
    assert_eq!(count(7), "7");
    assert_eq!(count(1611), "1,611");
    assert_eq!(count(1234567), "1,234,567");
    assert!(bucket(100) < bucket(110));
    assert_eq!(bucket(100), bucket(101));
    assert_eq!(scaled(50, 2000), 25);
    assert_eq!(scaled(1, 3000), 1);
    assert_eq!(tie("job", "a"), tie("job", "a"));
    assert_ne!(tie("job", "a"), tie("job", "b"));
}

#[test]
fn the_plan_without_a_network_says_so() {
    let costs = Costs::parse(COSTS, "c.toml").unwrap();
    let mut local = NodeReport::new("here", Os::Linux, Arch::X64, 8);
    local.memory_mb = 16 << 10;
    local.tools = ["cargo", "git", "bash", "coreutils"].iter().map(|s| s.to_string()).collect();
    let plan = schedule(flow_jobs(FLOW, &costs), vec![local], &BTreeMap::new(), &Model::default(), &costs);
    let store = Store { root: checkout().join(format!("target/azci-plan-{}", std::process::id())) };
    let view = View::of(&plan.nodes, &costs);
    let text = plan.text_local(&view, &CacheView::of(&store, &plan));
    assert!(text.starts_with("not connected to a remote network: jobs can only run on this machine (8 cores, 16 GiB)"), "{text}");
    assert!(text.contains("6 jobs, 2 levels. 4 can start at once; the other 2 wait for their `needs`."), "{text}");
    assert!(text.contains("longest chain: a > b (2 jobs)"), "{text}");
    assert!(text.contains("this machine runs 2 jobs at a time (8 cores, jobs ask for 4)"), "{text}");
    assert!(text.contains("cache here: 0 of 2 compile steps answered (the cache is empty)"), "{text}");
    assert!(text.contains("connect a network with `azci node add`, or try a made-up one: azci plan --network fake:2nodes.toml"), "{text}");
    assert!(text.contains("jobs can run here"), "{text}");
}

#[test]
fn a_machine_with_one_slot_says_one_job_at_a_time() {
    let costs = Costs::parse(COSTS, "c.toml").unwrap();
    let mut local = NodeReport::new("here", Os::Linux, Arch::X64, 4);
    local.memory_mb = 16 << 10;
    local.tools = ["cargo", "git", "bash", "coreutils"].iter().map(|s| s.to_string()).collect();
    let plan = schedule(flow_jobs(FLOW, &costs), vec![local], &BTreeMap::new(), &Model::default(), &costs);
    let store = Store { root: checkout().join(format!("target/azci-plan-one-{}", std::process::id())) };
    let view = View::of(&plan.nodes, &costs);
    let text = plan.text_local(&view, &CacheView::of(&store, &plan));
    assert!(text.contains("this machine runs 1 job at a time (4 cores, jobs ask for 4)"), "{text}");
}

#[test]
fn the_plan_with_a_network_has_the_table() {
    let costs = Costs::parse(COSTS, "c.toml").unwrap();
    let network = FakeNetwork::parse(NETWORK, "n.toml").unwrap();
    let plan = schedule(flow_jobs(FLOW, &costs), network.reports(), &network.pools(), &Model::default(), &costs);
    let view = View::of(&plan.nodes, &costs);
    let text = plan.text(&view, 12);
    assert!(text.contains("6 jobs, 2 levels. 4 start at once."), "{text}");
    assert!(text.contains("gates first:"), "{text}");
    assert!(text.contains("free now") && text.contains("warm for") && text.contains("fetch"), "{text}");
    assert!(text.contains("mac"), "{text}");
    assert!(text.contains("view "), "{text}");
    assert!(text.contains("estimate: 5 min"), "{text}");
    assert!(text.contains("1 job cannot run on any node, and 1 more cannot start because it needs one of them"), "{text}");
    assert!(text.contains("apt-get"), "{text}");
    // the same plan again reads the same
    assert_eq!(text, plan.text(&view, 12));
    let explained = plan.explain(10);
    assert!(explained.contains("mac"), "{explained}");
    let json = plan.json();
    assert_eq!(json["levels"], 2);
    assert_eq!(json["makespan_s"], 300);
}

#[test]
fn a_command_is_planned_on_the_nodes() {
    let costs = Costs::parse(COSTS, "c.toml").unwrap();
    let network = FakeNetwork::parse(NETWORK, "n.toml").unwrap();
    let options = Arguments { like: Some("b".to_string()), ..Arguments::default() };
    assert_eq!(plan_command(&options, "cargo test -p azul-layout", &catalogue(), &costs, &network).unwrap(), 0);
    // no tool provides apt-get
    assert_eq!(plan_command(&options, "apt-get install x", &catalogue(), &costs, &network).unwrap(), 3);
    assert!(plan_command(&Arguments { like: Some("nope".to_string()), ..Arguments::default() }, "cargo test", &catalogue(), &costs, &network).is_err());
    // without a network the command runs here, and is told so
    assert_eq!(plan_command(&Arguments::default(), "cargo test", &catalogue(), &costs, &NoNetwork).unwrap(), 0);
}

#[test]
fn the_options_of_plan_are_read() {
    let args = |list: &[&str]| list.iter().map(|s| s.to_string()).collect::<Vec<_>>();
    let one = parse(&args(&["f.yml", "--network", "fake:n.toml", "--costs", "c.toml", "--model", "share-setup,prefetch", "--job-cores", "2", "--explain"])).unwrap();
    assert_eq!(one.files, ["f.yml"]);
    assert_eq!(one.network.as_deref(), Some("fake:n.toml"));
    assert!(one.share_setup && one.prefetch && one.explain && one.called);
    assert_eq!(one.job_cores, Some(2));
    let two = parse(&args(&["--like", "b", "--", "cargo", "test"])).unwrap();
    assert_eq!(two.command.as_deref(), Some("cargo test"));
    assert!(parse(&args(&["--model", "magic"])).is_err());
    assert!(parse(&args(&["--bogus"])).is_err());
    assert!(parse(&args(&["--"])).is_err());
    assert!(parse(&args(&["--network"])).is_err());
    assert!(parse(&args(&["--job-cores", "many"])).is_err());
    assert!(network_of(&Store { root: checkout() }, Some("elsewhere")).is_err());
    assert!(!network_of(&Store { root: checkout() }, Some("none")).unwrap().connected());
}

fn master_network() -> FakeNetwork {
    FakeNetwork::parse(
        "[[node]]\narch = \"x64\"\nname = \"lin\"\ncount = 40\ncores = 4\n[[node]]\nname = \"mac\"\ncount = 8\nos = \"macos\"\narch = \"arm64\"\ncores = 4\nnative = true\n\
         [[node]]\nname = \"mac-intel\"\ncount = 4\nos = \"macos\"\narch = \"x64\"\ncores = 4\nnative = true\n\
         [[node]]\narch = \"x64\"\nname = \"win\"\ncount = 20\nos = \"windows\"\ncores = 4\nnative = true\n",
        "master-net.toml",
    )
    .unwrap()
}

#[test]
fn the_plan_of_master_places_every_job_it_can() {
    let costs = Costs::read(&Path::new(env!("CARGO_MANIFEST_DIR")).join("testdata/costs.rust.toml")).unwrap();
    assert!(costs.len() > 150, "{} jobs in the cost model", costs.len());
    let options = workflow::Options { root: Some(checkout()), facts: Context::new() };
    let file = Path::new(env!("CARGO_MANIFEST_DIR")).join("testdata/rust.yml.master");
    let mut flow = workflow::read_file(&file, &options).unwrap();
    flow.include_called(&options);
    let catalogue = catalogue();
    let report = check::check(&flow, &catalogue, options.root.as_deref());
    let jobs = jobs_of(&flow, &report, &catalogue, &costs, true);
    assert!(jobs.len() > 150, "{} jobs", jobs.len());
    let network = master_network();
    let plan = schedule(jobs, network.reports(), &network.pools(), &Model::default(), &costs);
    assert_eq!(plan.placed_count(), plan.jobs.len(), "{} cannot run, {} wait", plan.unrunnable.len(), plan.blocked.len());
    let (_, critical_s) = plan.critical();
    assert!(plan.makespan_s >= critical_s, "{} < {critical_s}", plan.makespan_s);
    assert!(plan.levels() >= 11);
    // a job a node placed starts after what it needs has ended
    for (i, job) in plan.jobs.iter().enumerate() {
        let placed = plan.placed[i].as_ref().unwrap();
        for &need in &job.needs {
            assert!(placed.ready_s >= plan.placed[need].as_ref().unwrap().end_s, "{} before {}", job.name, plan.jobs[need].name);
        }
    }
}

#[test]
fn fewer_nodes_take_longer() {
    let costs = Costs::read(&Path::new(env!("CARGO_MANIFEST_DIR")).join("testdata/costs.rust.toml")).unwrap();
    let options = workflow::Options { root: Some(checkout()), facts: Context::new() };
    let file = Path::new(env!("CARGO_MANIFEST_DIR")).join("testdata/rust.yml.master");
    let mut flow = workflow::read_file(&file, &options).unwrap();
    flow.include_called(&options);
    let catalogue = catalogue();
    let report = check::check(&flow, &catalogue, options.root.as_deref());
    let wall = |linux: u64| {
        let text = format!(
            "[[node]]\narch = \"x64\"\nname = \"lin\"\ncount = {linux}\ncores = 4\n[[node]]\nname = \"mac\"\ncount = 8\nos = \"macos\"\narch = \"arm64\"\ncores = 4\nnative = true\n\
             [[node]]\nname = \"mac-intel\"\ncount = 4\nos = \"macos\"\narch = \"x64\"\ncores = 4\nnative = true\n\
             [[node]]\narch = \"x64\"\nname = \"win\"\ncount = 20\nos = \"windows\"\ncores = 4\nnative = true\n"
        );
        let network = FakeNetwork::parse(&text, "n.toml").unwrap();
        let jobs = jobs_of(&flow, &report, &catalogue, &costs, true);
        schedule(jobs, network.reports(), &network.pools(), &Model::default(), &costs).makespan_s
    };
    let (two, eight, forty) = (wall(2), wall(8), wall(40));
    // the cells of a job with max-parallel wait for each other, so more machines stop helping early
    assert!(two >= eight && eight >= forty && two > forty, "{two} {eight} {forty}");
}

const THREE: &str = "jobs:
  a:
    runs-on: ubuntu-22.04
    steps:
      - run: echo
  b:
    runs-on: ubuntu-22.04
    steps:
      - run: echo
  c:
    runs-on: ubuntu-22.04
    steps:
      - run: echo
";

#[test]
fn others_hold_slots_of_a_pool_for_a_while() {
    let costs = "[seconds]\n\"a\" = 100\n";
    let one = "jobs:\n  a:\n    runs-on: ubuntu-22.04\n    steps:\n      - run: echo\n";
    let free = "[[node]]\narch = \"x64\"\nname = \"n\"\ncount = 4\ncores = 4\npool = \"gh\"\n[pool.gh]\nslots = 2\n";
    assert_eq!(plan_of(one, costs, free, &Model::default()).makespan_s, 100);
    // one slot of two is held until second 150: no wait
    let half = format!("{free}[busy]\ngh = [[0, 150]]\n");
    assert_eq!(plan_of(one, costs, &half, &Model::default()).makespan_s, 100);
    // both are held, one until 150 and one until 200: the job starts at 150
    let full = format!("{free}[busy]\ngh = [[0, 150], [0, 200]]\n");
    let plan = plan_of(one, costs, &full, &Model::default());
    assert_eq!(plan.makespan_s, 250);
    assert_eq!(plan.placed[0].as_ref().unwrap().queue_s, 150);
    // a span that starts later does not hold up a job that is done before it
    let later = format!("{free}[busy]\ngh = [[500, 900], [500, 900]]\n");
    assert_eq!(plan_of(one, costs, &later, &Model::default()).makespan_s, 100);
}

#[test]
fn a_job_waits_for_a_gap_and_not_only_for_the_end_of_the_last_span() {
    let costs = "[seconds]\n\"a\" = 100\n\"b\" = 100\n\"c\" = 100\n";
    // one slot: held 0-50, free 50-60, held 60-300: the jobs start when it is free, not before
    let network = "[[node]]\narch = \"x64\"\nname = \"n\"\ncount = 3\ncores = 4\npool = \"gh\"\n[pool.gh]\nslots = 1\n[busy]\ngh = [[0, 50], [60, 300]]\n";
    let plan = plan_of(THREE, costs, network, &Model::default());
    // the first job takes the gap at 50. The others wait for the span that ends at 300: the
    // spans of others are fixed, so the slot is not free before it
    let mut starts: Vec<u64> = plan.placed.iter().flatten().map(|p| p.start_s).collect();
    starts.sort();
    assert_eq!(starts, vec![50, 300, 400]);
}

#[test]
fn a_node_in_two_pools_needs_a_slot_in_both() {
    let costs = "[seconds]\n\"a\" = 100\n\"b\" = 100\n\"c\" = 100\n";
    let network = "[[node]]\narch = \"x64\"\nname = \"n\"\ncount = 3\ncores = 4\npool = [\"all\", \"small\"]\n[pool.all]\nslots = 3\n[pool.small]\nslots = 1\n";
    assert_eq!(plan_of(THREE, costs, network, &Model::default()).makespan_s, 300);
    let wide = "[[node]]\narch = \"x64\"\nname = \"n\"\ncount = 3\ncores = 4\npool = [\"all\", \"small\"]\n[pool.all]\nslots = 3\n[pool.small]\nslots = 3\n";
    assert_eq!(plan_of(THREE, costs, wide, &Model::default()).makespan_s, 100);
    // the busy spans of the outer pool hold the job back although the inner one is free
    let held = format!("{wide}[busy]\nall = [[0, 40], [0, 40], [0, 40]]\n");
    assert_eq!(plan_of(THREE, costs, &held, &Model::default()).makespan_s, 140);
}

#[test]
fn a_hosted_runner_takes_only_jobs_of_its_own_system() {
    let text = "jobs:\n  c:\n    runs-on: ubuntu-22.04\n    steps:\n      - run: git status\n";
    let costs = "[seconds]\n\"c\" = 10\n";
    let hosted = "[[node]]\nname = \"m\"\nos = \"macos\"\narch = \"arm64\"\nsame_os = true\n";
    let plan = plan_of(text, costs, hosted, &Model::default());
    assert_eq!(plan.placed_count(), 0);
    assert_eq!(plan.unrunnable[0].1, vec!["no node runs linux jobs".to_string()]);
    // a node of the system that is closed says so, and the system is not the reason
    let closed = "[[node]]\narch = \"x64\"\nname = \"l\"\nos = \"linux\"\nsame_os = true\nstate = \"closed\"\n";
    let plan = plan_of(text, costs, closed, &Model::default());
    assert_eq!(plan.placed_count(), 0);
    assert!(plan.unrunnable[0].1[0].contains("l: it is closed"), "{:?}", plan.unrunnable);
    let loose = "[[node]]\nname = \"m\"\nos = \"macos\"\narch = \"arm64\"\n";
    assert_eq!(plan_of(text, costs, loose, &Model::default()).placed_count(), 1);
}

#[test]
fn a_runner_that_starts_first_adds_its_delay_to_the_setup() {
    let text = "jobs:\n  c:\n    runs-on: ubuntu-22.04\n    steps:\n      - run: echo\n";
    let costs = "[seconds]\n\"c\" = 50\n";
    let network = "[[node]]\narch = \"x64\"\nname = \"n\"\ncores = 4\nstart_delay_s = 4\n";
    let plan = plan_of(text, costs, network, &Model::default());
    assert_eq!(plan.makespan_s, 54);
    assert_eq!(plan.placed[0].as_ref().unwrap().setup_s, 4);
}

#[test]
fn a_replayed_run_drops_the_jobs_it_did_not_run() {
    let costs = Costs::parse("[meta]\nruns = [7]\nreplay = true\n[seconds]\n\"a\" = 100\n\"b\" = 200\n", "r.toml").unwrap();
    assert!(costs.replay);
    let options = Options { root: None, facts: Context::new() };
    let workflow = workflow::read(FLOW, "t.yml", &options).unwrap();
    let catalogue = catalogue();
    let report = check::check(&workflow, &catalogue, None);
    let (jobs, dropped) = jobs_and_drops(&workflow, &report, &catalogue, &costs, false);
    let names: Vec<&str> = jobs.iter().map(|j| j.name.as_str()).collect();
    assert_eq!(names, ["a", "b"]);
    assert_eq!(dropped, 4);
    // what needs a dropped job starts anyway: b still needs a, and nothing else is left over
    assert_eq!(jobs[1].needs, vec![0]);
    // without the flag the same model keeps every job
    let plain = Costs::parse("[seconds]\n\"a\" = 100\n", "r.toml").unwrap();
    let (jobs, dropped) = jobs_and_drops(&workflow, &report, &catalogue, &plain, false);
    assert_eq!((jobs.len(), dropped), (6, 0));
}

#[test]
fn a_dropped_job_does_not_hold_back_what_needs_it() {
    let costs = Costs::parse("[meta]\nreplay = true\n[seconds]\n\"after_w\" = 5\n", "r.toml").unwrap();
    let options = Options { root: None, facts: Context::new() };
    let workflow = workflow::read(FLOW, "t.yml", &options).unwrap();
    let catalogue = catalogue();
    let report = check::check(&workflow, &catalogue, None);
    let (jobs, _) = jobs_and_drops(&workflow, &report, &catalogue, &costs, true);
    assert_eq!(jobs.len(), 1);
    assert!(jobs[0].needs.is_empty());
}

#[test]
fn max_parallel_keeps_the_cells_of_a_job_in_a_line() {
    let text = "jobs:
  lib:
    runs-on: ubuntu-22.04
    strategy:
      max-parallel: 1
      matrix:
        t: [x, y]
    steps:
      - run: echo ${{ matrix.t }}
  free:
    runs-on: ubuntu-22.04
    strategy:
      matrix:
        t: [p, q]
    steps:
      - run: echo ${{ matrix.t }}
";
    let costs = "[seconds]\n\"lib (x)\" = 100\n\"lib (y)\" = 100\n\"free (p)\" = 100\n\"free (q)\" = 100\n";
    let network = "[[node]]\narch = \"x64\"\nname = \"n\"\ncount = 4\ncores = 4\n";
    let plan = plan_of(text, costs, network, &Model::default());
    assert_eq!(plan.placed_count(), 4);
    // the cells of `free` run together; those of `lib` one after the other
    assert_eq!(plan.makespan_s, 200);
    let start = |name: &str| plan.placed[index(&plan, name)].as_ref().unwrap().start_s;
    assert_eq!(start("free (p)"), start("free (q)"));
    assert_ne!(start("lib (x)"), start("lib (y)"));
}

#[test]
fn a_queue_delay_holds_no_slot() {
    let text = "jobs:\n  a:\n    runs-on: ubuntu-22.04\n    steps:\n      - run: echo\n  b:\n    runs-on: ubuntu-22.04\n    steps:\n      - run: echo\n";
    let costs = "[seconds]\n\"a\" = 100\n\"b\" = 100\n";
    // one slot, a wait of 50 s before a job can take it: both wait together, then one after the other
    let network = "[[node]]\narch = \"x64\"\nname = \"n\"\ncores = 4\nqueue_delay_s = 50\n";
    let plan = plan_of(text, costs, network, &Model::default());
    assert_eq!(plan.makespan_s, 50 + 100 + 100);
    let starts: Vec<u64> = plan.placed.iter().map(|p| p.as_ref().unwrap().start_s).collect();
    assert_eq!(starts, vec![50, 150]);
}

// ---------------------------------------------------------------------------------------
// the two lanes

const LANE_FLOW: &str = "jobs:
  heavy:
    runs-on: ubuntu-22.04
    steps:
      - run: cargo build --profile prod-release -p azul-dll --features=dist
  light:
    runs-on: ubuntu-22.04
    steps:
      - run: cargo build -p azul-css
  after_heavy:
    needs: heavy
    runs-on: ubuntu-22.04
    steps:
      - run: echo done
";

const LANE_COSTS: &str = "[seconds]\n\"heavy\" = 1000\n\"light\" = 100\n\"after_heavy\" = 10\n";

/// A small node of an AzCI machine, a big one that allows the native lane, one that has no lockdown, and a hosted runner.
const LANE_NETWORK: &str = "[[node]]
arch = \"x64\"
name = \"small\"
cores = 4
memory_gb = 8
tools = [\"cargo\", \"git\", \"bash\", \"coreutils\"]
[[node]]
arch = \"x64\"
name = \"big\"
cores = 4
memory_gb = 64
native = true
lockdown = true
tools = [\"cargo\", \"git\", \"bash\", \"coreutils\"]
";

/// The numbers of the file, with the cache switched off: the tests of the lanes do not depend on the measured hit share.
fn lanes() -> LaneModel {
    LaneModel::built_in().with_cache(Some(0.0)).unwrap()
}

fn plan_with(flow: &str, costs: &str, network: &str, lanes: Option<LaneModel>) -> Plan {
    let costs = Costs::parse(costs, "costs.toml").unwrap();
    let network = FakeNetwork::parse(network, "net.toml").unwrap();
    let options = Options { root: None, facts: Context::new() };
    let workflow = workflow::read(flow, "t.yml", &options).unwrap();
    let report = check::check(&workflow, &catalogue(), None);
    let mut jobs = jobs_of(&workflow, &report, &catalogue(), &costs, false);
    if let Some(lanes) = &lanes {
        set_over_cap(&mut jobs, &workflow, lanes);
    }
    let model = Model { busy: network.busy(), lanes, ..Model::default() };
    schedule(jobs, network.reports(), &network.pools(), &model, &costs)
}

fn lane_plan(network: &str, lanes: Option<LaneModel>) -> Plan {
    plan_with(LANE_FLOW, LANE_COSTS, network, lanes)
}

fn run_of(plan: &Plan, name: &str) -> u64 {
    plan.placed[index(plan, name)].as_ref().unwrap_or_else(|| panic!("{name} is not placed")).run_s
}

#[test]
fn without_a_lane_model_every_node_runs_a_job_as_the_cost_model_measured_it() {
    let plan = lane_plan(LANE_NETWORK, None);
    assert_eq!(run_of(&plan, "heavy"), 1000);
    assert_eq!(run_of(&plan, "light"), 100);
    assert_eq!(plan.over_cap_jobs(), 0);
    assert_eq!(plan.native_lane_jobs(), 0);
    assert_eq!(plan.compile_unknown(), 0);
    assert!(plan.summary().ends_with("over_cap_jobs=0 native_lane_jobs=0 memory_waits=0 compile_unknown=0"), "{}", plan.summary());
}

#[test]
fn the_wasm_lane_takes_the_speed_ratio_longer_for_the_compile_and_the_native_lane_what_was_measured() {
    let plan = lane_plan(LANE_NETWORK, Some(lanes()));
    // heavy compiles azul_layout (264 s) and azul (166 s) over the cap: those run natively as measured, the other 570 s take 3.4 times
    let heavy = plan.placed[index(&plan, "heavy")].as_ref().unwrap();
    assert_eq!(plan.nodes[heavy.node].name, "big", "{}", heavy.why);
    assert_eq!(heavy.native_s, 264 + 166);
    assert_eq!(heavy.run_s, 264 + 166 + 1938);
    // nothing in `light` is over the cap: all of it is compile, and wasm
    assert_eq!(run_of(&plan, "light"), 340);
    // a job without a cargo command that compiles runs as measured
    assert_eq!(run_of(&plan, "after_heavy"), 10);
    assert_eq!(plan.over_cap_jobs(), 1);
    assert_eq!(plan.native_lane_jobs(), 1);
    // the cost model has no steps: the two jobs that compile count as compile as a whole
    assert_eq!(plan.compile_unknown(), 2);
    let text = plan.lanes_text();
    assert!(text.contains("1 jobs compile a crate over the cap (azul (4962 MiB), azul_layout (5346 MiB)); 1 of them run in the native lane, 0 cannot run"), "{text}");
    assert!(text.contains("32 GiB: 39 rustc of 139 MiB (median)"), "{text}");
    assert!(text.contains("128 GiB: 161 rustc of 139 MiB (median)"), "{text}");
}

#[test]
fn the_plan_says_how_many_jobs_the_lane_model_changes_and_a_compile_in_a_script_is_not_one_of_them() {
    // two jobs with a cargo command that compiles, one without; a job that builds through a script looks like the third
    let plan = lane_plan(LANE_NETWORK, Some(lanes()));
    let text = plan.lanes_text();
    assert!(text.contains("the model changes the seconds of 2 of 3 jobs, those with a cargo command that compiles in their steps; the other 1 run as the cost model has them"), "{text}");
    let flow = "jobs:
  scripted:
    runs-on: ubuntu-22.04
    steps:
      - run: bash scripts/build_everything.sh
";
    let plan = plan_with(flow, "[seconds]\n\"scripted\" = 600\n", LANE_NETWORK, Some(lanes()));
    assert_eq!(run_of(&plan, "scripted"), 600, "a job whose compile is in a script is as measured");
    let text = plan.lanes_text();
    assert!(text.contains("the model changes the seconds of 0 of 1 jobs"), "{text}");
    assert!(text.contains("a compile inside a script or an action cannot be seen"), "{text}");
}

#[test]
fn only_the_steps_that_compile_take_the_speed_ratio_longer() {
    let flow = "jobs:
  mixed:
    runs-on: ubuntu-22.04
    steps:
      - name: Checkout
        run: git status
      - name: Build
        run: cargo build -p azul-css
      - run: cargo check --target wasm32-wasip1 -p azul-css
      - name: Tests of the shell
        run: echo test
";
    let costs = "[seconds]\n\"mixed\" = 1000\n[steps.\"mixed\"]\n\"Checkout\" = 100\n\"Build\" = 600\n\"Run cargo check --target wasm32-wasip1 -p azul-css\" = 200\n\"Tests of the shell\" = 100\n";
    let plan = plan_with(flow, costs, LANE_NETWORK, Some(lanes()));
    assert_eq!(plan.jobs[0].compile_s, Some(800));
    // 200 s of shell as measured, and 800 s of compile times 3.4
    assert_eq!(run_of(&plan, "mixed"), 200 + 2720);
    assert_eq!(plan.compile_unknown(), 0);
    // a hit of the cache takes its share of the compile seconds away, not of the rest
    let half = lanes().with_cache(Some(0.5)).unwrap();
    assert_eq!(run_of(&plan_with(flow, costs, LANE_NETWORK, Some(half)), "mixed"), 200 + 1360);
    let all = lanes().with_cache(Some(1.0)).unwrap();
    assert_eq!(run_of(&plan_with(flow, costs, LANE_NETWORK, Some(all)), "mixed"), 200);
    // a compiling step that the cost model does not know by name makes the whole job count
    let without = costs.replace("\"Run cargo check --target wasm32-wasip1 -p azul-css\" = 200\n", "");
    let plan = plan_with(flow, &without, LANE_NETWORK, Some(lanes()));
    assert_eq!(plan.jobs[0].compile_s, None);
    assert_eq!(plan.compile_unknown(), 1);
    assert_eq!(run_of(&plan, "mixed"), 3400);
    // a node that runs the steps as they are takes neither the ratio nor the cache
    let hosted = "[[node]]\narch = \"x64\"\nname = \"gh\"\ntier = \"cloud\"\ncores = 4\nmemory_gb = 16\ntools = [\"cargo\", \"git\", \"bash\", \"coreutils\"]\n";
    let all = lanes().with_cache(Some(1.0)).unwrap();
    assert_eq!(run_of(&plan_with(flow, costs, hosted, Some(all)), "mixed"), 1000);
}

#[test]
fn the_cache_of_both_sides_takes_the_share_from_a_hosted_runner_too() {
    let flow = "jobs:
  mixed:
    runs-on: ubuntu-22.04
    steps:
      - name: Checkout
        run: git status
      - name: Build
        run: cargo build -p azul-css
";
    let costs = "[seconds]\n\"mixed\" = 1000\n[steps.\"mixed\"]\n\"Checkout\" = 200\n\"Build\" = 800\n";
    let hosted = "[[node]]\narch = \"x64\"\nname = \"gh\"\ntier = \"cloud\"\ncores = 4\nmemory_gb = 16\ntools = [\"cargo\", \"git\", \"bash\", \"coreutils\"]\n";
    let half = lanes().with_cache(Some(0.5)).unwrap();
    // as it is: a hosted runner has no cache of this kind
    assert_eq!(run_of(&plan_with(flow, costs, hosted, Some(half.clone())), "mixed"), 1000);
    // both sides cached alike: half of the 800 compile seconds, the checkout as it was, no ratio
    let both = half.with_cache_native(true);
    assert_eq!(run_of(&plan_with(flow, costs, hosted, Some(both.clone())), "mixed"), 200 + 400);
    assert!(plan_with(flow, costs, hosted, Some(both)).lanes_text().contains("on every node, hosted runners too"));
    let alone = lanes().with_cache(Some(0.5)).unwrap();
    assert!(plan_with(flow, costs, hosted, Some(alone)).lanes_text().contains("on the nodes of the wasm lane"));
}

#[test]
fn the_floor_of_a_plan_is_the_chain_of_jobs_that_ends_last() {
    let flow = "jobs:
  first:
    runs-on: ubuntu-22.04
    steps:
      - run: echo one
  second:
    needs: first
    runs-on: ubuntu-22.04
    steps:
      - run: echo two
  side:
    runs-on: ubuntu-22.04
    steps:
      - run: echo side
";
    let costs = "[seconds]\n\"first\" = 100\n\"second\" = 300\n\"side\" = 50\n";
    let plan = plan_with(flow, costs, LANE_NETWORK, Some(lanes()));
    let names: Vec<&str> = plan.floor().iter().map(|i| plan.jobs[*i].name.as_str()).collect();
    assert_eq!(names, ["first", "second"]);
    let text = plan.floor_text();
    assert!(text.starts_with("what ends the plan, first job first:"), "{text}");
    assert!(text.contains("the chain has 2 jobs (0 hosted)"), "{text}");
    assert!(text.contains(&format!("the plan ends at {}", duration(plan.makespan_s))), "{text}");
    // nothing placed: nothing to say
    let none = Plan { placed: vec![None; plan.jobs.len()], ..plan.clone() };
    assert!(none.floor().is_empty());
    assert!(none.floor_text().is_empty());
}

#[test]
fn a_cache_hit_takes_a_share_of_the_native_part_as_well() {
    let half = lanes().with_cache(Some(0.5)).unwrap();
    let plan = lane_plan(LANE_NETWORK, Some(half));
    // 1000 s of compile, half of them hit: 500 s; the crates over the cap hit as much (430 -> 215); the rest 285 s times 3.4
    let heavy = plan.placed[index(&plan, "heavy")].as_ref().unwrap();
    assert_eq!(heavy.native_s, 215);
    assert_eq!(heavy.run_s, 215 + 969);
    assert_eq!(run_of(&plan, "light"), 170);
}

#[test]
fn the_steps_of_a_job_are_read_from_the_cost_file() {
    let costs = Costs::parse("[seconds]\n\"j\" = 100\n[steps.\"j\"]\n\"Build\" = 60\n\"Run cargo test\" = 30\n", "c.toml").unwrap();
    let hit = costs.find("j").into_iter().next().unwrap();
    assert_eq!(hit.steps.get("Build"), Some(&60));
    assert_eq!(hit.steps.len(), 2);
    // a job without a table has no steps; a table that is not numbers is left out
    let costs = Costs::parse("[seconds]\n\"j\" = 100\n\"k\" = 5\n[steps.\"k\"]\n\"Build\" = \"slow\"\n", "c.toml").unwrap();
    assert!(costs.find("j")[0].steps.is_empty());
    assert!(costs.find("k")[0].steps.is_empty());
}

#[test]
fn the_jobs_at_once_on_a_node_must_fit_in_its_memory() {
    let flow = "jobs:
  a:
    runs-on: ubuntu-22.04
    steps:
      - run: cargo test -p azul-layout --lib
  b:
    runs-on: ubuntu-22.04
    steps:
      - run: cargo test -p azul-layout --lib
";
    let costs = "[seconds]\n\"a\" = 100\n\"b\" = 100\n";
    let node = |gb: u32| format!("[[node]]\narch = \"x64\"\nname = \"big\"\ncores = 8\nmemory_gb = {gb}\nnative = true\nlockdown = true\ntools = [\"cargo\", \"git\", \"bash\", \"coreutils\"]\n");
    // one azul_layout test build holds 3 * 809 + (7828 + 670) MB: two of them do not fit in 16 GB, and do in 32
    let small = plan_with(flow, costs, &node(16), Some(lanes()));
    let (a, b) = (small.placed[index(&small, "a")].as_ref().unwrap(), small.placed[index(&small, "b")].as_ref().unwrap());
    assert_eq!(a.mem_mb, 10925);
    assert_eq!((a.start_s, a.end_s, a.mem_wait_s), (0, 100, 0));
    assert_eq!((b.start_s, b.end_s, b.mem_wait_s), (100, 200, 100), "the second waits until the first has let go of its memory");
    assert_eq!(small.memory_waits(), 1);
    assert_eq!(small.makespan_s, 200);
    let big = plan_with(flow, costs, &node(32), Some(lanes()));
    assert_eq!(big.makespan_s, 100, "both at once");
    assert_eq!(big.memory_waits(), 0);
    // a node whose memory after the shared part cannot hold the processes of a job at all takes no such job
    let tiny = plan_with(flow, costs, &node(8).replace("native = true", "native = false"), Some(lanes()));
    assert_eq!(tiny.unrunnable.len(), 2);
    // a node of the lane model that holds nothing of this kind has no waits
    assert_eq!(plan_with(flow, costs, &node(16), None).memory_waits(), 0);
}

#[test]
fn a_job_that_does_not_fit_a_small_node_says_how_much_it_holds() {
    let flow = "jobs:\n  a:\n    runs-on: ubuntu-22.04\n    steps:\n      - run: cargo build -p azul-css\n";
    let costs = "[seconds]\n\"a\" = 10\n";
    // three processes of 139 + 670 MB and one of azul_css (990 MB of heap, a debug build) hold 4087 MB; a node of 4 GB has 3566 MB left after the shared part
    let node = "[[node]]\narch = \"x64\"\nname = \"tiny\"\ncores = 4\nmemory_gb = 4\ntools = [\"cargo\", \"git\", \"bash\", \"coreutils\"]\n";
    let plan = plan_with(flow, costs, node, Some(lanes()));
    assert_eq!(plan.unrunnable.len(), 1);
    assert!(plan.unrunnable[0].1.iter().any(|r| r.contains("hold 4087 MiB at once, and the node has 3566 MiB left")), "{:?}", plan.unrunnable);
}

#[test]
fn a_job_over_the_cap_cannot_run_without_the_native_lane_and_what_needs_it_waits() {
    let mut lanes = lanes();
    lanes.native_lane = false;
    let plan = lane_plan(LANE_NETWORK, Some(lanes));
    let (_, why) = plan.unrunnable.iter().find(|(i, _)| plan.jobs[*i].name == "heavy").unwrap();
    assert!(why.iter().any(|r| r.contains("azul_layout (5346 MiB) is over the 4096 MiB of a wasm step, and the native lane is off")), "{why:?}");
    assert_eq!(plan.blocked, [index(&plan, "after_heavy")]);
    assert_eq!(plan.placed_count(), 1);
    assert_eq!(plan.native_lane_jobs(), 0);
    assert!(plan.lanes_text().contains("0 of them run in the native lane, 1 cannot run"), "{}", plan.lanes_text());
}

#[test]
fn the_native_lane_needs_memory_native_steps_and_the_lockdown() {
    // 64 GB and native, but no lockdown
    let no_lockdown = LANE_NETWORK.replace("lockdown = true\n", "");
    let plan = lane_plan(&no_lockdown, Some(lanes()));
    let (_, why) = plan.unrunnable.iter().find(|(i, _)| plan.jobs[*i].name == "heavy").unwrap();
    assert!(why.iter().any(|r| r.contains("needs the native lane, a node with 16384 MiB that allows native steps and has the lockdown")), "{why:?}");
    // the lockdown and the permission, but 8 GB
    let small = LANE_NETWORK.replace("memory_gb = 64", "memory_gb = 8");
    let plan = lane_plan(&small, Some(lanes()));
    assert!(plan.unrunnable.iter().any(|(i, _)| plan.jobs[*i].name == "heavy"));
    // memory and the lockdown, but native steps are not allowed
    let not_allowed = LANE_NETWORK.replace("native = true\n", "");
    let plan = lane_plan(&not_allowed, Some(lanes()));
    assert!(plan.unrunnable.iter().any(|(i, _)| plan.jobs[*i].name == "heavy"));
}

#[test]
fn a_hosted_runner_runs_everything_as_measured_and_takes_a_job_over_the_cap() {
    let hosted = "[[node]]\narch = \"x64\"\nname = \"gh\"\ntier = \"cloud\"\ncores = 4\nmemory_gb = 16\ntools = [\"cargo\", \"git\", \"bash\", \"coreutils\"]\n";
    let network = FakeNetwork::parse(hosted, "net.toml").unwrap();
    assert_eq!(network.nodes[0].lane, Lane::Native, "a cloud node runs the steps as they are");
    let plan = lane_plan(hosted, Some(lanes()));
    assert_eq!(plan.unrunnable.len(), 0);
    assert_eq!(run_of(&plan, "heavy"), 1000);
    assert_eq!(run_of(&plan, "light"), 100);
    assert_eq!(plan.native_lane_jobs(), 0, "that is no native lane of a wasm node");
    // a node can be told its lane in the file
    let own_native = "[[node]]\narch = \"x64\"\nname = \"n\"\nlane = \"native\"\ncores = 4\ntools = [\"cargo\", \"git\", \"bash\", \"coreutils\"]\n";
    assert_eq!(FakeNetwork::parse(own_native, "n.toml").unwrap().nodes[0].lane, Lane::Native);
    assert!(FakeNetwork::parse("[[node]]\narch = \"x64\"\nname = \"n\"\nlane = \"fast\"\n", "n.toml").unwrap_err().contains("is not wasm or native"));
}

#[test]
fn the_ratios_are_parameters_of_the_model() {
    let faster = lanes().with_ratios(Some(2.0), None).unwrap();
    assert_eq!(run_of(&lane_plan(LANE_NETWORK, Some(faster)), "light"), 200);
    let heap = lanes().with_ratios(None, Some(2.0)).unwrap();
    // turso_core (2898 MB) is over the cap with twice the heap: `heavy` has three crates over it, `light` still none
    let plan = lane_plan(LANE_NETWORK, Some(heap));
    assert_eq!(plan.jobs[index(&plan, "heavy")].over_cap.len(), 3);
    assert!(plan.jobs[index(&plan, "light")].over_cap.is_empty());
}

#[test]
fn the_json_of_a_plan_tells_the_lanes() {
    let plan = lane_plan(LANE_NETWORK, Some(lanes()));
    let json = plan.json();
    assert_eq!(json["lanes"]["wasm_speed_ratio"], 3.4);
    assert_eq!(json["lanes"]["wasm_private_mb"], 670);
    assert_eq!(json["lanes"]["cache_hit_share"], 0.0);
    assert_eq!(json["compile_unknown"], 2);
    let heavy = json["jobs"].as_array().unwrap().iter().find(|j| j["name"] == "heavy").unwrap();
    assert_eq!(heavy["placed"]["native_s"], 430);
    assert_eq!(heavy["over_cap"][0]["crate"], "azul");
    assert_eq!(heavy["peak_mb"], 5346);
    assert!(heavy["placed"]["mem_mb"].as_u64().unwrap() > 0);
    let plan = lane_plan(LANE_NETWORK, None);
    assert!(plan.json()["lanes"].is_null());
}

#[test]
fn jobs_that_are_ready_together_start_in_the_order_of_the_workflow_when_the_queue_is_fifo() {
    let flow = "jobs:
  short:
    runs-on: ubuntu-22.04
    steps:
      - run: git status
  long:
    runs-on: ubuntu-22.04
    steps:
      - run: git status
  after:
    needs: long
    runs-on: ubuntu-22.04
    steps:
      - run: git status
";
    let costs = "[seconds]\n\"short\" = 10\n\"long\" = 100\n\"after\" = 100\n";
    let node = "[[node]]\narch = \"x64\"\nname = \"n\"\ncores = 4\ntools = [\"git\", \"bash\", \"coreutils\"]\n";
    // by default the job with the longest chain behind it starts first
    let by_rank = plan_of(flow, costs, node, &Model::default());
    assert_eq!(by_rank.placed[index(&by_rank, "short")].as_ref().unwrap().start_s, 100);
    // a queue of hosted runners starts them as the workflow lists them
    let fifo = plan_of(flow, costs, node, &Model { fifo: true, ..Model::default() });
    assert_eq!(fifo.placed[index(&fifo, "short")].as_ref().unwrap().start_s, 0);
    assert_eq!(fifo.placed[index(&fifo, "long")].as_ref().unwrap().start_s, 10);
    let args: Vec<String> = ["--model", "fifo,prefetch"].iter().map(|s| s.to_string()).collect();
    let parsed = parse(&args).unwrap();
    assert!(parsed.fifo && parsed.prefetch && !parsed.share_setup);
    let error = parse(&["--model".to_string(), "sideways".to_string()]).err().unwrap();
    assert!(error.contains("share-setup, prefetch or fifo"), "{error}");
}

#[test]
fn a_node_name_longer_than_its_column_keeps_the_columns_in_line() {
    let costs = Costs::parse(COSTS, "c.toml").unwrap();
    let network = FakeNetwork::parse("[[node]]\narch = \"x64\"\nname = \"a-node-with-a-long-name\"\ncores = 8\n[[node]]\narch = \"x64\"\nname = \"b\"\ncores = 8\n", "n.toml").unwrap();
    let plan = schedule(flow_jobs(FLOW, &costs), network.nodes.clone(), &BTreeMap::new(), &Model::default(), &costs);
    let text = plan.text(&View::of(&plan.nodes, &costs), 10);
    let header = text.lines().find(|l| l.starts_with("node ")).expect("header");
    let column = header.find("free now").expect("column");
    for name in ["a-node-with-a-long-name", "b "] {
        let row = text.lines().find(|l| l.starts_with(name)).expect("row");
        assert!(row[column..].starts_with(|c: char| c.is_ascii_digit()), "{text}");
    }
}

#[test]
fn a_node_with_no_arch_is_an_error_that_names_the_file_the_node_and_the_choices() {
    let why = FakeNetwork::parse("[[node]]\nname = \"laptop\"\nos = \"macos\"\n", "my-network.toml").unwrap_err();
    assert_eq!(why, "my-network.toml: node laptop: it has no arch: write arch = \"x64\" or arch = \"arm64\"");
    // both are taken, with the names the systems use
    for (text, arch) in [("x64", Arch::X64), ("x86_64", Arch::X64), ("amd64", Arch::X64), ("arm64", Arch::Arm64), ("aarch64", Arch::Arm64)] {
        let network = FakeNetwork::parse(&format!("[[node]]\nname = \"n\"\narch = \"{text}\"\n"), "n.toml").unwrap();
        assert_eq!(network.nodes[0].arch, arch, "{text}");
    }
}

const TWO_ARCHES: &str = "jobs:
  x:
    runs-on: ubuntu-22.04
    steps:
      - run: git status
  y:
    runs-on: ubuntu-22.04-arm
    steps:
      - run: git status
";

#[test]
fn a_hosted_runner_takes_only_jobs_of_its_own_architecture_and_the_reason_names_it() {
    let costs = "[seconds]\n\"x\" = 10\n\"y\" = 10\n";
    let both = "[[node]]\nname = \"hx\"\nos = \"linux\"\narch = \"x64\"\nsame_os = true\n[[node]]\nname = \"ha\"\nos = \"linux\"\narch = \"arm64\"\nsame_os = true\n";
    let plan = plan_of(TWO_ARCHES, costs, both, &Model::default());
    assert_eq!((node_of(&plan, "x"), node_of(&plan, "y")), ("hx", "ha"));
    // the other way round the nodes are listed: the same
    let reversed = "[[node]]\nname = \"ha\"\nos = \"linux\"\narch = \"arm64\"\nsame_os = true\n[[node]]\nname = \"hx\"\nos = \"linux\"\narch = \"x64\"\nsame_os = true\n";
    let plan = plan_of(TWO_ARCHES, costs, reversed, &Model::default());
    assert_eq!((node_of(&plan, "x"), node_of(&plan, "y")), ("hx", "ha"));
    // runners of one architecture only: the job of the other has no node, and the one reason says which
    let only_x64 = "[[node]]\nname = \"hx\"\nos = \"linux\"\narch = \"x64\"\nsame_os = true\ncount = 2\n";
    let plan = plan_of(TWO_ARCHES, costs, only_x64, &Model::default());
    assert_eq!(plan.placed_count(), 1);
    assert_eq!(plan.unrunnable[0].1, vec!["no node runs arm64 jobs".to_string()]);
    let only_arm = "[[node]]\nname = \"ha\"\nos = \"linux\"\narch = \"arm64\"\nsame_os = true\n";
    let plan = plan_of(TWO_ARCHES, costs, only_arm, &Model::default());
    assert_eq!(plan.unrunnable[0].1, vec!["no node runs x64 jobs".to_string()]);
    // one node of each kind, but the arm one is closed: the reason is the state of that node, with the architecture of the other
    let mixed = "[[node]]\nname = \"hx\"\nos = \"linux\"\narch = \"x64\"\nsame_os = true\n[[node]]\nname = \"ha\"\nos = \"linux\"\narch = \"arm64\"\nsame_os = true\nstate = \"closed\"\n";
    let plan = plan_of(TWO_ARCHES, costs, mixed, &Model::default());
    let why = &plan.unrunnable[0].1;
    assert!(why.iter().any(|line| line == "hx: it is x64 and the job runs on arm64"), "{why:?}");
    assert!(why.iter().any(|line| line == "ha: it is closed"), "{why:?}");
}

#[test]
fn a_native_step_runs_only_where_the_system_and_the_architecture_are_the_jobs() {
    let flow = "jobs:\n  m:\n    runs-on: macos-15\n    steps:\n      - run: codesign -s - app\n  i:\n    runs-on: macos-15-intel\n    steps:\n      - run: codesign -s - app\n";
    let costs = "[seconds]\n\"m\" = 30\n\"i\" = 30\n";
    let own = |arch: &str| format!("[[node]]\nname = \"mac-{arch}\"\nos = \"macos\"\narch = \"{arch}\"\nnative = true\n");
    let both = format!("{}{}", own("arm64"), own("x64"));
    let plan = plan_of(flow, costs, &both, &Model::default());
    assert_eq!((node_of(&plan, "m"), node_of(&plan, "i")), ("mac-arm64", "mac-x64"));
    // the Mac of the owner is Apple silicon: an Intel job has no place on it, and the reason says why
    let plan = plan_of(flow, costs, &own("arm64"), &Model::default());
    assert_eq!(node_of(&plan, "m"), "mac-arm64");
    let (job, why) = &plan.unrunnable[0];
    assert_eq!(plan.jobs[*job].name, "i");
    assert_eq!(why, &vec!["mac-arm64: a step runs natively: the job runs on x64 and this node is arm64".to_string()]);
    // a job that names no architecture is taken by either
    let unnamed = "jobs:\n  u:\n    runs-on: self-hosted\n    steps:\n      - run: git status\n";
    let free = "[seconds]\n\"u\" = 5\n";
    for arch in ["x64", "arm64"] {
        let plan = plan_of(unnamed, free, &format!("[[node]]\nname = \"n\"\narch = \"{arch}\"\nsame_os = true\n"), &Model::default());
        assert_eq!(plan.placed_count(), 1, "{arch}");
    }
}

const DISPATCH_FLOW: &str = "on:
  workflow_dispatch:
    inputs:
      run_mode:
        type: choice
        options: [ci, deploy]
        default: ci
jobs:
  build:
    if: github.event.inputs.run_mode == 'ci'
    runs-on: ubuntu-22.04
    steps:
      - run: cargo build
  ship:
    if: github.event.inputs.run_mode == 'deploy'
    runs-on: ubuntu-22.04
    steps:
      - name: Sign
        run: codesign -s - x
      - run: cargo build
";

/// The plan of `DISPATCH_FLOW` with the arguments of `azci plan` after the file name. The file is in a checkout of its own: the `Cargo.lock` of this
/// repository has packages from git, so here each cargo command would go to a native node.
fn plan_of_file(extra: &[&str]) -> Result<Plan, String> {
    let thread: String = format!("{:?}", std::thread::current().id()).chars().filter(char::is_ascii_digit).collect();
    let folder = Scratch::new(checkout().join(format!("target/azci-plan-event-{}-{thread}", std::process::id())));
    let file = folder.join(".github/workflows/f.yml");
    fs::create_dir_all(file.parent().unwrap()).unwrap();
    fs::write(&file, DISPATCH_FLOW).unwrap();
    let mut args = vec![file.display().to_string()];
    args.extend(extra.iter().map(|s| s.to_string()));
    let options = parse(&args)?;
    let network = FakeNetwork::parse(NETWORK, "n.toml").unwrap();
    plan_workflow(&file, &options, &catalogue(), &Costs::default(), &network).map(|(plan, _)| plan)
}

#[test]
fn the_event_and_the_inputs_decide_which_jobs_are_in_the_plan() {
    let names = |plan: &Plan| plan.jobs.iter().map(|j| j.name.clone()).collect::<Vec<_>>();
    // no event: the reader knows nothing of the run, so both jobs are in, and nothing is said about a run
    let none = plan_of_file(&[]).unwrap();
    assert_eq!(names(&none), ["build", "ship"]);
    assert_eq!((none.skipped, none.run.as_str()), (0, ""));
    assert_eq!(none.run_line(), "");
    assert!(none.json()["run"].is_null());
    // a dispatch with the default of the file
    let ci = plan_of_file(&["--event", "workflow_dispatch"]).unwrap();
    assert_eq!(names(&ci), ["build"]);
    assert_eq!((ci.skipped, ci.run.as_str()), (1, "workflow_dispatch with run_mode=ci"));
    assert_eq!(ci.run_line(), "run: workflow_dispatch with run_mode=ci. 1 job is left out by its `if`.\n");
    // an input alone is the input of a dispatch
    let deploy = plan_of_file(&["--input", "run_mode=deploy"]).unwrap();
    assert_eq!(names(&deploy), ["ship"]);
    assert_eq!(deploy.run, "workflow_dispatch with run_mode=deploy");
    let json = deploy.json();
    assert_eq!(json["run"], "workflow_dispatch with run_mode=deploy");
    assert_eq!(json["skipped_jobs"], 1);
    // a push has no inputs, so no job is in
    let push = plan_of_file(&["--event", "push"]).unwrap();
    assert!(push.jobs.is_empty());
    assert_eq!(push.run_line(), "run: push. 2 jobs are left out by their `if`.\n");
}

#[test]
fn an_event_or_an_input_that_does_not_fit_is_an_error_that_names_it() {
    let why = plan_of_file(&["--event", "push", "--input", "a=b"]).err().unwrap();
    assert!(why.contains("--input belongs to --event workflow_dispatch"), "{why}");
    let why = plan_of_file(&["--input", "nope=1"]).err().unwrap();
    assert!(why.contains("f.yml: --input nope: the workflow has no such input (it has run_mode)"), "{why}");
    let why = plan_of_file(&["--input", "run_mode=other"]).err().unwrap();
    assert!(why.contains("--input run_mode=other: one of ci, deploy"), "{why}");
    let why = plan_of_file(&["--event", "Push!"]).err().unwrap();
    assert!(why.contains("--event"), "{why}");
    assert!(plan_of_file(&["--event"]).is_err());
    assert!(plan_of_file(&["--input"]).is_err());
}

#[test]
fn every_job_of_the_plan_lists_its_steps_with_the_flag_of_check() {
    let deploy = plan_of_file(&["--input", "run_mode=deploy", "--steps"]).unwrap();
    let ship = &deploy.jobs[0];
    assert_eq!(ship.steps.len(), 2);
    assert_eq!((ship.steps[0].label.as_str(), ship.steps[0].wasm), ("Sign", check::Wasm::Native));
    assert_eq!(ship.steps[1].wasm, check::Wasm::Yes);
    assert_eq!(
        deploy.steps_line(),
        "steps: 1 of 2 can run in WASM, 1 only on a node that allows native steps, 0 cannot, 0 are unsure, 0 are skipped by their `if` (azci plan --steps lists them)\n"
    );
    let listing = deploy.steps_text(10);
    assert!(listing.starts_with("ship\n"), "{listing}");
    assert!(listing.contains("1 native   Sign  [codesign: "), "{listing}");
    assert!(listing.contains("2 wasm     cargo build"), "{listing}");
    // more jobs than the limit are counted, not listed
    let all = plan_of_file(&[]).unwrap();
    assert!(all.steps_text(1).ends_with("... and 1 more job (--all lists them)"), "{}", all.steps_text(1));
    // the json has the steps of each job from 1
    let json = deploy.json();
    assert_eq!(json["jobs"][0]["steps"][0]["step"], 1);
    assert_eq!(json["jobs"][0]["steps"][0]["wasm"], "native");
    assert_eq!(json["jobs"][0]["steps"][1]["label"], "cargo build");
    // the options are read
    let options = parse(&["f.yml", "--steps", "--event", "push", "--input", "a=b"].map(String::from)).unwrap();
    assert!(options.steps);
    assert_eq!((options.event.as_deref(), options.inputs.as_slice()), (Some("push"), ["a=b".to_string()].as_slice()));
}

#[test]
fn the_plan_counts_the_steps_of_all_its_jobs() {
    let plan = plan_of(FLOW, COSTS, NETWORK, &Model::default());
    // a, b, c and after_w run programs of the store; m has codesign; w has apt-get
    assert_eq!(
        plan.steps_line(),
        "steps: 4 of 6 can run in WASM, 1 only on a node that allows native steps, 1 cannot, 0 are unsure, 0 are skipped by their `if` (azci plan --steps lists them)\n"
    );
}

const KVM_FLOW: &str = "jobs:
  vm:
    runs-on: ubuntu-22.04
    steps:
      - run: qemu-system-x86_64 -enable-kvm -m 1G disk.img
  plain:
    runs-on: ubuntu-22.04
    steps:
      - run: git status
";

const KVM_COSTS: &str = "[meta]
runs = [1]
[seconds]
\"vm\" = 60
\"plain\" = 10
";

const KVM_NODES: &str = "[[node]]
arch = \"x64\"
name = \"plain\"
cores = 8
tools = [\"git\"]
[[node]]
arch = \"x64\"
name = \"kvm\"
cores = 8
kvm = true
tools = [\"git\"]
";

#[test]
fn a_job_that_needs_kvm_goes_to_a_node_with_kvm() {
    let network = FakeNetwork::parse(KVM_NODES, "n.toml").unwrap();
    assert_eq!(network.nodes.iter().map(|n| n.kvm).collect::<Vec<_>>(), [false, true]);
    let plan = plan_of(KVM_FLOW, KVM_COSTS, KVM_NODES, &Model::default());
    assert_eq!(plan.placed_count(), 2);
    assert_eq!(node_of(&plan, "vm"), "kvm");
    assert!(plan.jobs[index(&plan, "vm")].kvm && !plan.jobs[index(&plan, "vm")].native);
    assert!(!plan.jobs[index(&plan, "plain")].kvm);
}

#[test]
fn without_a_node_with_kvm_the_job_cannot_run_and_the_plan_says_why() {
    let nodes = "[[node]]\narch = \"x64\"\nname = \"plain\"\ncores = 8\ntools = [\"git\"]\n";
    let plan = plan_of(KVM_FLOW, KVM_COSTS, nodes, &Model::default());
    assert_eq!(plan.unrunnable.len(), 1);
    assert_eq!(plan.jobs[plan.unrunnable[0].0].name, "vm");
    assert_eq!(plan.unrunnable[0].1.len(), 1);
    assert!(plan.unrunnable[0].1[0].starts_with("no node has /dev/kvm"), "{:?}", plan.unrunnable);
    // with a node that is not of the right kind next to a node with kvm, the node without says why it was passed over
    let scheduler_nodes = FakeNetwork::parse(KVM_NODES, "n.toml").unwrap().nodes;
    let job = plan.jobs[index(&plan, "vm")].clone();
    let model = Model::default();
    let costs = Costs::default();
    let scheduler = Scheduler { nodes: &scheduler_nodes, model: &model, costs: &costs, state: Vec::new(), pools: BTreeMap::new(), groups: BTreeMap::new() };
    assert_eq!(
        scheduler.why_not(&job, &scheduler_nodes[0]).as_deref(),
        Some("a step needs /dev/kvm: only a node with kvm = true can take the job (kvm no: the nodes file has no line kvm)")
    );
    assert_eq!(scheduler.why_not(&job, &scheduler_nodes[1]), None);
}

#[test]
fn a_node_says_in_its_facts_whether_it_has_kvm() {
    let base = "cores=4\nmemory_mb=8192\nos=linux\narch=x64\ntools=git\n";
    assert!(parse_facts("n", &format!("{base}kvm=yes\nkvm_why=/dev/kvm opens for reading and writing by this user\n")).unwrap().kvm);
    assert!(!parse_facts("n", &format!("{base}kvm=no\nkvm_why=there is no /dev/kvm on this machine\n")).unwrap().kvm);
    assert!(!parse_facts("n", base).unwrap().kvm, "a node of an older build says nothing, so it has none");
    // what this machine prints has the two lines, and reads back as what the probe says
    let text = facts_text();
    assert!(text.lines().any(|l| l == "kvm=yes" || l == "kvm=no"), "{text}");
    assert!(text.lines().any(|l| l.starts_with("kvm_why=")), "{text}");
    assert_eq!(parse_facts("here", &text).unwrap().kvm, crate::kvm::probe().usable);
}

#[test]
fn a_command_that_needs_kvm_is_planned_on_a_node_with_kvm_only() {
    let costs = Costs::parse(COSTS, "c.toml").unwrap();
    let options = Arguments { seconds: Some(60), ..Arguments::default() };
    let command = "qemu-system-x86_64 -enable-kvm -m 1G disk.img";
    let with = FakeNetwork::parse(&of_here(KVM_NODES), "n.toml").unwrap();
    assert_eq!(plan_command(&options, command, &catalogue(), &costs, &with).unwrap(), 0);
    let without = FakeNetwork::parse(&of_here("[[node]]\narch = \"x64\"\nname = \"plain\"\ncores = 8\n"), "n.toml").unwrap();
    assert_eq!(plan_command(&options, command, &catalogue(), &costs, &without).unwrap(), 3);
    // the same words inside bash -c, and a command with no flag for it
    assert_eq!(plan_command(&options, "bash -c 'qemu-kvm disk.img'", &catalogue(), &costs, &without).unwrap(), 3);
    assert_eq!(plan_command(&options, "git status", &catalogue(), &costs, &without).unwrap(), 0);
}

#[test]
fn bytes_and_memory_are_told_in_mebibytes_and_gibibytes() {
    assert_eq!(memory_text(16384), "16 GiB");
    assert_eq!(memory_text(15900), "16 GiB");
    assert_eq!(memory_text(0), "? GiB");
}

const LINUX_FLOW: &str = "jobs:
  vm:
    runs-on: ubuntu-22.04
    steps:
      - run: '@linux --until-line AZCI-KVM-OK --timeout 120 qemu-system-x86_64 -accel kvm -m 64'
  plain:
    runs-on: ubuntu-22.04
    steps:
      - run: git status
";

const LINUX_NODES: &str = "[[node]]
arch = \"x64\"
name = \"plain\"
cores = 8
tools = [\"git\"]
[[node]]
arch = \"x64\"
name = \"lists\"
cores = 8
kvm = true
native_linux = [\"qemu-system-x86_64\", \"qemu-img\"]
tools = [\"git\"]
";

#[test]
fn a_job_with_a_linux_step_goes_to_a_node_that_listed_its_program() {
    let network = FakeNetwork::parse(LINUX_NODES, "n.toml").unwrap();
    assert_eq!(network.nodes[0].native_linux.len(), 0);
    assert_eq!(network.nodes[1].native_linux.iter().map(String::as_str).collect::<Vec<_>>(), ["qemu-img", "qemu-system-x86_64"]);
    let plan = plan_of(LINUX_FLOW, KVM_COSTS, LINUX_NODES, &Model::default());
    assert_eq!(plan.placed_count(), 2);
    assert_eq!(node_of(&plan, "vm"), "lists");
    let job = &plan.jobs[index(&plan, "vm")];
    assert_eq!(job.linux.iter().map(String::as_str).collect::<Vec<_>>(), ["qemu-system-x86_64"]);
    assert!(!job.native && job.kvm, "a step of the list is no Mac step, and its guest needs the device of the node");
    assert!(plan.jobs[index(&plan, "plain")].linux.is_empty());
}

#[test]
fn when_every_node_lacks_the_program_the_job_is_unrunnable_and_the_plan_says_which_line_to_type() {
    let nodes = "[[node]]\narch = \"x64\"\nname = \"plain\"\ncores = 8\ntools = [\"git\"]\n";
    let plan = plan_of(LINUX_FLOW, KVM_COSTS, nodes, &Model::default());
    assert_eq!(plan.unrunnable.len(), 1);
    assert_eq!(plan.jobs[plan.unrunnable[0].0].name, "vm");
    // the guest needs the device as well, so the node without both is told both
    assert_eq!(plan.unrunnable[0].1.len(), 2, "{:?}", plan.unrunnable);
    assert!(plan.unrunnable[0].1[0].starts_with("no node has /dev/kvm"), "{:?}", plan.unrunnable);
    assert_eq!(plan.unrunnable[0].1[1], crate::native_linux::split_note("qemu-system-x86_64"));
    assert!(plan.unrunnable[0].1[1].ends_with("azci native allow linux qemu-system-x86_64 --repo OWNER/NAME"), "{:?}", plan.unrunnable);
    // a node that listed another program says why it was passed over
    let scheduler_nodes = FakeNetwork::parse(LINUX_NODES, "n.toml").unwrap().nodes;
    let job = plan.jobs[index(&plan, "vm")].clone();
    let model = Model::default();
    let costs = Costs::default();
    let scheduler = Scheduler { nodes: &scheduler_nodes, model: &model, costs: &costs, state: Vec::new(), pools: BTreeMap::new(), groups: BTreeMap::new() };
    // the node that lacks both says the first thing that stops it: the device
    assert!(scheduler.why_not(&job, &scheduler_nodes[0]).is_some_and(|why| why.starts_with("a step needs /dev/kvm")));
    assert_eq!(scheduler.why_not(&job, &scheduler_nodes[1]), None);
}

const LIST_FLOW: &str = "jobs:
  plain:
    runs-on: ubuntu-22.04
    steps:
      - run: '@linux qemu-img info disk.img'
";

#[test]
fn a_command_with_a_linux_step_that_starts_an_iso_needs_the_device_and_the_list() {
    let costs = Costs::parse(COSTS, "c.toml").unwrap();
    let options = Arguments { seconds: Some(60), ..Arguments::default() };
    let command = "@linux --timeout 600 qemu-system-x86_64 -cdrom azci.iso -boot d";
    let with = FakeNetwork::parse(&of_here(LINUX_NODES), "n.toml").unwrap();
    assert_eq!(plan_command(&options, command, &catalogue(), &costs, &with).unwrap(), 0);
    let listed_only = FakeNetwork::parse(&of_here("[[node]]\narch = \"x64\"\nname = \"listed\"\ncores = 8\nnative_linux = [\"qemu-system-x86_64\"]\n"), "n.toml").unwrap();
    assert_eq!(plan_command(&options, command, &catalogue(), &costs, &listed_only).unwrap(), 3);
    // the same program without a guest to start needs the list only
    assert_eq!(plan_command(&options, "@linux qemu-system-x86_64 --version", &catalogue(), &costs, &listed_only).unwrap(), 0);
}

#[test]
fn a_linux_step_that_starts_no_guest_needs_the_list_of_the_node_only() {
    let plan = plan_of(LIST_FLOW, KVM_COSTS, LINUX_NODES, &Model::default());
    let job = plan.jobs[index(&plan, "plain")].clone();
    assert!(!job.kvm && !job.native, "{job:?}");
    assert_eq!(job.linux.iter().map(String::as_str).collect::<Vec<_>>(), ["qemu-img"]);
    assert_eq!(node_of(&plan, "plain"), "lists");
    let scheduler_nodes = FakeNetwork::parse(LINUX_NODES, "n.toml").unwrap().nodes;
    let model = Model::default();
    let costs = Costs::default();
    let scheduler = Scheduler { nodes: &scheduler_nodes, model: &model, costs: &costs, state: Vec::new(), pools: BTreeMap::new(), groups: BTreeMap::new() };
    assert_eq!(scheduler.why_not(&job, &scheduler_nodes[0]), Some(crate::native_linux::plan_note("qemu-img")));
}

const ISO_FLOW: &str = "jobs:
  vm:
    runs-on: ubuntu-22.04
    steps:
      - run: '@linux --timeout 600 qemu-system-x86_64 -cdrom azci.iso -boot d -m 4G -nographic'
";

#[test]
fn a_job_that_starts_an_iso_goes_to_the_node_with_kvm_that_listed_qemu() {
    // two nodes list qemu, one of them has the device: the iso job goes to that one
    let nodes = "[[node]]
arch = \"x64\"
name = \"vps\"
cores = 8
native_linux = [\"qemu-system-x86_64\"]
[[node]]
arch = \"x64\"
name = \"box\"
cores = 8
kvm = true
native_linux = [\"qemu-system-x86_64\"]
";
    let plan = plan_of(ISO_FLOW, KVM_COSTS, nodes, &Model::default());
    assert_eq!(plan.placed_count(), 1);
    assert_eq!(node_of(&plan, "vm"), "box");
    let job = &plan.jobs[index(&plan, "vm")];
    assert!(job.kvm && job.linux.contains("qemu-system-x86_64"), "{job:?}");
    // a node with the device that lacks the program on its list does not take it
    let device_only = "[[node]]\narch = \"x64\"\nname = \"box\"\ncores = 8\nkvm = true\n";
    let plan = plan_of(ISO_FLOW, KVM_COSTS, device_only, &Model::default());
    assert_eq!(plan.unrunnable.len(), 1);
    assert_eq!(plan.unrunnable[0].1, [crate::native_linux::split_note("qemu-system-x86_64")]);
}

/// What `azci __facts` printed on lane 1 of the VPS, a virtual machine without the device, and on a box with it.
const FACTS_VPS: &str = "cores=8\nmemory_mb=16384\nos=linux\narch=x64\ntools=git\nkvm=no\nkvm_why=there is no /dev/kvm: this machine is itself a virtual machine, and its host does not pass the virtualization on\nnative_linux=qemu-system-x86_64\n";
const FACTS_BOX: &str = "cores=16\nmemory_mb=65536\nos=linux\narch=x64\ntools=git\nkvm=yes\nkvm_why=/dev/kvm opens for reading and writing by this user\nnative_linux=qemu-system-x86_64\n";

fn plan_on(text: &str, nodes: Vec<NodeReport>) -> Plan {
    let costs = Costs::parse(KVM_COSTS, "costs.toml").unwrap();
    schedule(flow_jobs(text, &costs), nodes, &BTreeMap::new(), &Model::default(), &costs)
}

#[test]
fn a_node_keeps_the_sentence_of_its_probe_and_the_flag_it_measured() {
    let vps = parse_facts("azbuild-vps1", FACTS_VPS).unwrap();
    assert!(!vps.kvm && vps.kvm_why.starts_with("there is no /dev/kvm: this machine is itself a virtual machine"), "{vps:?}");
    assert!(vps.kvm_answer().starts_with("kvm no: there is no /dev/kvm"), "{}", vps.kvm_answer());
    let boxed = parse_facts("box", FACTS_BOX).unwrap();
    assert!(boxed.kvm && boxed.kvm_answer() == "kvm yes: /dev/kvm opens for reading and writing by this user", "{boxed:?}");
    // the node of an older build sends no line about the device
    let older = parse_facts("old", "cores=4\nmemory_mb=8192\nos=linux\narch=x64\ntools=git\n").unwrap();
    assert!(!older.kvm && older.kvm_answer().contains("an older build of azci"), "{}", older.kvm_answer());
    // this machine says what its own probe says, in the flag and in the sentence
    let here = local_report();
    let probe = crate::kvm::probe();
    assert_eq!((here.kvm, here.kvm_why.as_str()), (probe.usable, probe.why.as_str()));
}

#[test]
fn the_iso_job_goes_to_the_node_whose_probe_said_yes_and_the_other_says_why_it_was_passed_over() {
    let nodes = || vec![parse_facts("azbuild-vps1", FACTS_VPS).unwrap(), parse_facts("box", FACTS_BOX).unwrap()];
    let plan = plan_on(ISO_FLOW, nodes());
    assert_eq!(plan.placed_count(), 1);
    assert_eq!(node_of(&plan, "vm"), "box");
    let scheduler_nodes = nodes();
    let model = Model::default();
    let costs = Costs::default();
    let scheduler = Scheduler { nodes: &scheduler_nodes, model: &model, costs: &costs, state: Vec::new(), pools: BTreeMap::new(), groups: BTreeMap::new() };
    let job = plan.jobs[index(&plan, "vm")].clone();
    let why = scheduler.why_not(&job, &scheduler_nodes[0]).unwrap();
    assert!(why.starts_with("a step needs /dev/kvm") && why.contains("kvm no: there is no /dev/kvm: this machine is itself a virtual machine"), "{why}");
    assert_eq!(scheduler.why_not(&job, &scheduler_nodes[1]), None);
}

#[test]
fn when_no_node_has_the_device_the_plan_lists_the_nodes_it_asked_and_what_each_answered() {
    let only_vps = vec![parse_facts("azbuild-vps1", FACTS_VPS).unwrap(), parse_facts("lane2", FACTS_VPS).unwrap()];
    let plan = plan_on(ISO_FLOW, only_vps);
    assert_eq!(plan.unrunnable.len(), 1);
    let first = &plan.unrunnable[0].1[0];
    assert!(first.starts_with("no node has /dev/kvm: a step starts a guest with KVM"), "{first}");
    assert!(first.contains("Asked: azbuild-vps1: kvm no: there is no /dev/kvm: this machine is itself a virtual machine"), "{first}");
    assert!(first.contains("; lane2: kvm no: "), "{first}");
    // the text of the plan shows the first reason of the jobs that cannot run
    let text = plan.unrunnable_text(5);
    assert!(text.contains("Asked: azbuild-vps1: kvm no"), "{text}");
    // more nodes than the line names are counted
    let many: Vec<NodeReport> = (0..11).map(|n| parse_facts(&format!("n{n}"), FACTS_VPS).unwrap()).collect();
    let plan = plan_on(ISO_FLOW, many);
    assert!(plan.unrunnable[0].1[0].ends_with("; and 3 more"), "{:?}", plan.unrunnable);
}

#[test]
fn a_node_says_in_its_facts_which_programs_it_listed() {
    let base = "cores=4\nmemory_mb=8192\nos=linux\narch=x64\ntools=git\n";
    let listed = |text: &str| parse_facts("n", &format!("{base}{text}")).unwrap().native_linux.into_iter().collect::<Vec<_>>();
    assert_eq!(listed("native_linux=qemu-img,qemu-system-x86_64\n"), ["qemu-img", "qemu-system-x86_64"]);
    assert_eq!(listed("kvm=yes\nnative_linux=\n"), Vec::<String>::new());
    // a node of an older build sends other lines, so its list is empty; refused and malformed names are left out
    assert_eq!(listed(""), Vec::<String>::new());
    assert_eq!(listed("native_linux=sh,qemu-img,a b,-x\n"), ["qemu-img"]);
    // what this machine prints has the line, and reads back as the list of this user
    let text = facts_text();
    assert!(text.lines().any(|l| l.starts_with("native_linux=")), "{text}");
    let here = parse_facts("here", &text).unwrap().native_linux;
    assert!(here.iter().all(|name| crate::native_linux::valid_name(name).is_ok() && !crate::native_linux::refused(name)), "{here:?}");
}

#[test]
fn a_command_with_a_linux_step_is_planned_on_a_node_that_listed_its_program_only() {
    let costs = Costs::parse(COSTS, "c.toml").unwrap();
    let options = Arguments { seconds: Some(60), ..Arguments::default() };
    let command = "@linux --timeout 60 qemu-img info disk.img";
    let with = FakeNetwork::parse(&of_here(LINUX_NODES), "n.toml").unwrap();
    assert_eq!(plan_command(&options, command, &catalogue(), &costs, &with).unwrap(), 0);
    let without = FakeNetwork::parse(&of_here("[[node]]\narch = \"x64\"\nname = \"plain\"\ncores = 8\n"), "n.toml").unwrap();
    assert_eq!(plan_command(&options, command, &catalogue(), &costs, &without).unwrap(), 3);
    assert_eq!(plan_command(&options, "@linux qemu-nbd -c x", &catalogue(), &costs, &with).unwrap(), 3);
}

/// A network of an x86-64 machine and an ARM one, both with `/dev/kvm` and the same list.
fn mixed() -> Vec<NodeReport> {
    [("intel", Arch::X64), ("arm", Arch::Arm64)]
        .into_iter()
        .map(|(name, arch)| NodeReport { kvm: true, native: true, native_linux: BTreeSet::from(["qemu-img".to_string()]), ..NodeReport::new(name, Os::Linux, arch, 8) })
        .collect()
}

#[test]
fn a_native_step_goes_to_the_processor_it_asks_for_and_a_wasm_job_to_any() {
    let nodes = mixed();
    let on = |job: &PlanJob| best(job, &nodes).map(|(at, _)| nodes[at].name.clone());
    for (arch, name) in [(Arch::X64, "intel"), (Arch::Arm64, "arm")] {
        assert_eq!(on(&PlanJob::in_wasm("@linux qemu-img info disk.img", arch)), Ok(name.to_string()));
        assert_eq!(on(&PlanJob { native: true, os: Os::Linux, arch, ..PlanJob::plain("make") }), Ok(name.to_string()));
    }
    // a command in WASM goes where there is the least to do, whatever the processor
    let mut busy = mixed();
    busy[0].press(2.0, 0, 8);
    let (at, why) = best(&PlanJob::in_wasm("cargo test", Arch::X64), &busy).unwrap();
    assert_eq!(busy[at].name, "arm", "{why}");
    // nobody has the processor: each machine says so
    let why = best(&PlanJob { native: true, os: Os::Linux, arch: Arch::Arm64, ..PlanJob::plain("make") }, &busy[..1]).unwrap_err();
    assert!(why.len() == 1 && why[0].starts_with("intel: ") && why[0].contains("arm64"), "{why:?}");
}

#[test]
fn the_best_machine_is_the_one_that_knows_the_job_then_the_idle_one_then_the_first() {
    let mut nodes = mixed();
    let job = PlanJob::plain("cargo test");
    let on = |nodes: &[NodeReport]| best(&job, nodes).map(|(at, _)| at);
    assert_eq!(on(&nodes), Ok(0), "a job stays when nothing is gained elsewhere");
    nodes[0].press(0.05, 0, 8);
    assert_eq!(on(&nodes), Ok(0), "a little load is no reason to go");
    nodes[0].press(0.0, 4, 8);
    assert_eq!(on(&nodes), Ok(1), "half of the places are taken");
    nodes[0].knows = 1;
    assert_eq!(on(&nodes), Ok(0));
    nodes[0].state = State::Refuses("its disk is low".to_string());
    assert_eq!(on(&nodes), Ok(1));
    nodes[1].state = State::Closed;
    assert_eq!(best(&job, &nodes), Err(vec!["intel: its disk is low".to_string(), "arm: it is closed".to_string()]));
}
