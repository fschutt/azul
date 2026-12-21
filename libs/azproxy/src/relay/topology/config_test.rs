use azul_storage::testing::TempDir;

use super::*;

fn replicas() -> Topology {
    let mut second = Node::new("db2", "mysql://shop@db2:3306/shop", "DB_PASSWORD");
    second.role = Role::Replica;
    Topology { kind: Kind::Replicas, epoch: 3, nodes: vec![Node::new("db1", "mysql://shop@db1:3306/shop", "DB_PASSWORD"), second], ..Topology::default() }
}

fn sharded() -> Topology {
    let shard = |name: &str, shard: &str| Node { shard: shard.to_string(), ..Node::new(name, &format!("libsql://{name}.example.org:443"), "DB_TOKEN") };
    let nodes = vec![shard("a1", "a"), shard("b1", "b"), shard("c1", "c")];
    let map = even_map(&["a".to_string(), "b".to_string(), "c".to_string()]);
    Topology { kind: Kind::Sharded, nodes, shard_claim: Some("tenant".to_string()), shard_args: [("h_1".to_string(), 2)].into(), shard_map: map, ..Topology::default() }
}

#[test]
fn the_file_reads_back_as_it_was_written() {
    for topology in [replicas(), sharded()] {
        assert_eq!(super::super::command::from_json(&super::super::command::to_json(&topology)), Ok(topology.clone()));
        assert_eq!(Topology::parse(&topology.to_toml()), Ok(topology));
    }
}

#[test]
fn a_topology_that_does_not_fit_together_is_refused() {
    let mut two = replicas();
    two.nodes[1].role = Role::Primary;
    assert!(two.check().unwrap_err().contains("exactly one primary"));
    let mut twice = replicas();
    twice.nodes[1].address = "mysql://shop@DB1:3306/shop".to_string();
    assert!(twice.check().unwrap_err().contains("same server"));
    let mut open = replicas();
    open.nodes[0].address = "mysql://shop:geheim@db1/shop".to_string();
    let said = open.check().unwrap_err();
    assert!(said.contains("must not hold the password") && !said.contains("geheim"), "{said}");
    let mut pair = replicas();
    pair.kind = Kind::MultiPrimary;
    for node in &mut pair.nodes {
        node.role = Role::Member;
    }
    assert!(pair.check().unwrap_err().contains("at least 3"));
    let mut plain = replicas();
    plain.nodes[1].tls = TlsMode::Disabled;
    assert!(plain.check().unwrap_err().contains("unprotected"));
    let mut keyless = sharded();
    (keyless.shard_claim, keyless.shard_args) = (None, BTreeMap::new());
    assert!(keyless.check().unwrap_err().contains("need a key"));
    let mut hole = sharded();
    hole.shard_map[1].from += 1;
    assert!(hole.check().unwrap_err().contains("is wrong"));
}

#[test]
fn a_file_with_an_unknown_key_or_a_wrong_value_is_refused() {
    let good = replicas().to_toml();
    assert!(Topology::parse(&format!("max_lags = 3\n{good}")).unwrap_err().contains("max_lags"));
    assert!(Topology::parse(&good.replace("epoch = 3", "epoch = 0")).unwrap_err().contains("epoch"));
    assert!(Topology::parse(&good.replace("\"replica\"", "\"slave\"")).unwrap_err().contains("role is"));
    assert!(Topology::parse("").is_err());
}

#[test]
fn rows_that_would_stay_behind_are_noticed() {
    let one = Topology { nodes: vec![Node::new("db1", "libsql://a1.example.org:443", "DB_TOKEN")], ..Topology::default() };
    let several = sharded();
    // All rows are on a1, and the even map gives two thirds of the keys to others.
    assert!(several.keeps_the_data_of(&one).unwrap_err().contains("another shard"));
    let mut first = several.clone();
    first.shard_map = vec![Range { shard: "a".to_string(), from: 0, to: BUCKETS - 1 }];
    assert_eq!(first.keeps_the_data_of(&one), Ok(()));
    assert!(several.keeps_the_data_of(&first).unwrap_err().contains("map"));
    let mut other_claim = several.clone();
    other_claim.shard_claim = Some("company".to_string());
    assert!(other_claim.keeps_the_data_of(&several).is_err());
    let mut more = several.clone();
    more.shard_args.insert("h_2".to_string(), 1);
    assert_eq!(more.keeps_the_data_of(&several), Ok(()), "another statement with the same key moves nothing");
}

#[test]
fn an_epoch_only_goes_up() {
    let held = TempDir::new("azproxy-topology");
    let dir = held.path().join("relay");
    let first = replicas();
    first.save(&dir).unwrap();
    first.save(&dir).unwrap();
    let mut other = first.clone();
    other.max_lag_s = 9;
    assert!(other.save(&dir).unwrap_err().contains("epoch 3 already"));
    other.epoch = 4;
    other.save(&dir).unwrap();
    assert_eq!(Topology::load(&dir), Ok(Some(other)));
}

#[test]
fn every_bucket_has_one_shard_and_the_keys_spread() {
    let topology = sharded();
    assert!((0..BUCKETS).all(|bucket| topology.shard_of(bucket).is_some()));
    let mut count = BTreeMap::new();
    for tenant in 0..3_000u32 {
        *count.entry(topology.shard_of(bucket_of(tenant.to_string().as_bytes())).unwrap().to_string()).or_insert(0u32) += 1;
    }
    assert!(count.values().all(|held| (800..1_200).contains(held)), "{count:?}");
}

#[test]
fn a_server_is_the_same_without_its_usual_port() {
    let node = Node::new("db1", "mysql://shop@DB1.example.org/shop", "DB");
    assert!(node.is_at("mysql://shop@db1.example.org:3306/shop"));
    for other in ["mysql://shop@db1.example.org:3307/shop", "mysql://shop@db1.example.org/Shop", "mysql://boss@db1.example.org/shop", "mysql://shop@db2.example.org/shop", ""] {
        assert!(!node.is_at(other), "{other}");
    }
}

#[test]
fn a_cluster_that_becomes_shards_leaves_no_rows_behind() {
    let member = |name: &str, at: u16| Node { role: Role::Member, ..Node::new(name, &format!("mysql://shop@{name}.example.org:{at}/shop"), "DB") };
    let cluster = Topology { kind: Kind::MultiPrimary, nodes: vec![member("g1", 3306), member("g2", 3306)], ..Topology::default() };
    let shard = |name: &str, shard: &str| Node { shard: shard.to_string(), ..Node::new(name, &format!("mysql://shop@{name}.example.org:3306/shop"), "DB") };
    let shards = |nodes: Vec<Node>| Topology { kind: Kind::Sharded, nodes, shard_claim: Some("tenant".to_string()), shard_map: even_map(&["a".to_string(), "b".to_string()]), ..Topology::default() };
    assert!(shards(vec![shard("g1", "a"), shard("new", "b")]).keeps_the_data_of(&cluster).unwrap_err().contains("another shard"));
    assert_eq!(shards(vec![shard("g1", "a"), shard("g2", "b")]).keeps_the_data_of(&cluster), Ok(()), "both have every row");
    assert!(shards(vec![shard("x", "a"), shard("y", "b")]).keeps_the_data_of(&cluster).unwrap_err().contains("no server of the cluster"));
}

#[test]
fn a_switch_says_who_was_the_primary() {
    let mut topology = replicas();
    topology.nodes[1].former = 3;
    let text = topology.to_toml();
    assert_eq!((text.matches("former = 3").count(), Topology::parse(&text)), (1, Ok(topology.clone())));
    assert_eq!(super::super::command::from_json(&super::super::command::to_json(&topology)), Ok(topology.clone()));
    // A primary was no other one before: whoever makes it the primary again need not think of the mark.
    let again = text.replace("role = \"primary\"", "role = \"X\"").replacen("role = \"replica\"", "role = \"primary\"", 1).replace("role = \"X\"", "role = \"replica\"");
    assert!(Topology::parse(&again).unwrap().nodes.iter().all(|node| node.role != Role::Primary || node.former == 0));
}
