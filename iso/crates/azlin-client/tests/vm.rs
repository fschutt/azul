//! The AzDrive flows against a running environment: `azctl dev up --processes` (or `--vms` for the QEMU
//! nodes), then `azctl test client` (sets the variables below and runs these with `--ignored`), or by
//! hand: `AZLIN_TOKEN_URL=http://127.0.0.1:8081 cargo test -p azlin-client -- --ignored`.
//! With `AZLIN_IROH_NODE=<endpoint id>` and the `iroh` feature the same checks run over iroh.

use azlin_client::{Bucket, TokenServer};

fn token_url() -> Option<String> {
    std::env::var("AZLIN_TOKEN_URL").ok()
}

async fn bucket() -> anyhow::Result<Bucket> {
    let ts = TokenServer::new(&token_url().expect("AZLIN_TOKEN_URL"));
    let bundle = ts.signup("100GB", "client test").await?;
    Ok(Bucket::from_bundle(&bundle))
}

#[tokio::test]
#[ignore]
async fn signup_put_get_list_delete() -> anyhow::Result<()> {
    let b = bucket().await?;
    let data = b"hello azlin".to_vec();
    let etag = b.put("t/hello", data.clone()).await?;
    assert!(!etag.is_empty());
    assert_eq!(b.get("t/hello").await?, Some(data));
    assert_eq!(b.head("t/hello").await?.map(|x| x.0), Some(11));
    let l = b.list("t/", None).await?;
    assert!(l.contents.iter().any(|o| o.key == "t/hello"));
    b.delete("t/hello").await?;
    assert_eq!(b.get("t/hello").await?, None);
    Ok(())
}

#[tokio::test]
#[ignore]
async fn cas_only_one_writer_wins() -> anyhow::Result<()> {
    let b = bucket().await?;
    let first = b.put_if("t/meta.json", b"v1".to_vec(), None).await?;
    assert!(first.is_some(), "the first create wins");
    assert!(
        b.put_if("t/meta.json", b"v1b".to_vec(), None)
            .await?
            .is_none(),
        "a second create loses"
    );
    let etag = first.unwrap();
    let next = b.put_if("t/meta.json", b"v2".to_vec(), Some(&etag)).await?;
    assert!(next.is_some(), "update with the right etag");
    assert!(
        b.put_if("t/meta.json", b"v3".to_vec(), Some(&etag))
            .await?
            .is_none(),
        "stale etag loses"
    );
    Ok(())
}

#[tokio::test]
#[ignore]
async fn big_object_multipart_and_parallel_get() -> anyhow::Result<()> {
    let mut b = bucket().await?;
    b.part_size = azlin_proto::units::ByteSize::mib(5);
    let data: Vec<u8> = (0..23 * 1024 * 1024).map(|i| (i % 251) as u8).collect();
    let h = blake3::hash(&data);
    b.put("t/big.bin", data).await?;
    let back = b.get_parallel("t/big.bin").await?.expect("object");
    assert_eq!(blake3::hash(&back), h);
    Ok(())
}

#[tokio::test]
#[ignore]
async fn failover_to_a_direct_node_url() -> anyhow::Result<()> {
    let ts = TokenServer::new(&token_url().expect("AZLIN_TOKEN_URL"));
    let bundle = ts.signup("100GB", "failover test").await?;
    let mut b = Bucket::from_bundle(&bundle);
    b.put("t/f", b"x".to_vec()).await?;
    // the block endpoint goes away; the direct node URLs from the bundle take over
    b.endpoint = "http://127.0.0.1:1".into();
    assert!(
        !b.alternatives.lock().unwrap().is_empty(),
        "the bundle carries node URLs"
    );
    assert_eq!(b.get("t/f").await?, Some(b"x".to_vec()));
    Ok(())
}

#[cfg(feature = "iroh")]
#[tokio::test]
#[ignore]
async fn s3_over_iroh_roundtrip() -> anyhow::Result<()> {
    let node: iroh::EndpointId = std::env::var("AZLIN_IROH_NODE")
        .expect("AZLIN_IROH_NODE")
        .parse()?;
    let bundle = TokenServer::new(&token_url().expect("AZLIN_TOKEN_URL"))
        .signup("100GB", "iroh test")
        .await?;
    let ep = azlin_client::iroh_transport::endpoint().await?;
    let mut addr = iroh::EndpointAddr::new(node);
    if let Ok(a) = std::env::var("AZLIN_IROH_ADDR") {
        addr = addr.with_ip_addr(a.parse()?);
    }
    let b = Bucket::from_bundle(&bundle).with_transport(azlin_client::Transport::Iroh {
        endpoint: ep,
        node: addr,
    });
    b.put("t/iroh", b"over quic".to_vec()).await?;
    assert_eq!(b.get("t/iroh").await?, Some(b"over quic".to_vec()));
    Ok(())
}
