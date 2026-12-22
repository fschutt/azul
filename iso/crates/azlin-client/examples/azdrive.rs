//! What AzDrive does on first run: signup, store the bundle, write and read through the bucket.
//! `cargo run -p azlin-client --example azdrive -- http://127.0.0.1:8081`

use azlin_client::{Bucket, TokenServer};

#[tokio::main]
async fn main() -> anyhow::Result<()> {
    let base = std::env::args()
        .nth(1)
        .unwrap_or_else(|| "http://127.0.0.1:8081".into());
    let bundle = TokenServer::new(&base)
        .signup("100GB", "Azlin Storage")
        .await?;
    println!(
        "drive {} bucket {} at {}",
        bundle.drive_id(),
        bundle.bucket(),
        bundle.endpoint()
    );
    let b = Bucket::from_bundle(&bundle);
    b.put("example/hello.txt", b"hello".to_vec()).await?;
    println!(
        "read back: {:?}",
        b.get("example/hello.txt")
            .await?
            .map(|d| String::from_utf8_lossy(&d).to_string())
    );
    for o in b.list("example/", None).await?.contents {
        println!("  {} {} bytes", o.key, o.size);
    }
    Ok(())
}
