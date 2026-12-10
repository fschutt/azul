//! Throwaway: writes the golden files of the container of version 1 and of the earlier JSON vault
//! file, made by the code that is on master before the CRYPTO-49 change. Never landed.

use crate::container::{Container, Limits, NewVault};
use crate::crypto::{Envelope, KdfParams};
use crate::file;
use crate::testkit::{cheap, create_file, limits, sample_vault, ID, NOW};

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

fn put(dir: &std::path::Path, name: &str, bytes: &[u8]) {
    std::fs::write(dir.join(name), bytes).expect("write");
    println!("GOLDEN {name}: {} bytes", bytes.len());
}

#[test]
fn write_the_golden_files() {
    let dir = std::path::PathBuf::from(std::env::var("GOLDEN_OUT").expect("GOLDEN_OUT"));
    std::fs::create_dir_all(&dir).expect("dir");
    let password = "correct horse battery staple";

    // A container of version 1 with a small body that is no database.
    let kdf = KdfParams::with_cost(64, 2, 1).expect("salt");
    let image = b"golden image of a vault container, version 1: only bytes, no database";
    let (container, data_key) = Container::create(
        &NewVault {
            id: "golden-vault-id",
            name: "Golden",
            password,
            kdf,
            schema: 3,
            now: 1_790_000_000,
        },
        image,
        &Limits::standard(),
    )
    .expect("container");
    let (container, device) = container
        .add_device(&data_key, "Pixel 8", 1_790_000_100, &Limits::standard())
        .expect("device");
    put(&dir, "container_v1.azvault", &container.to_bytes());
    println!("GOLDEN container_v1 data_key {}", hex(data_key.as_bytes()));
    println!("GOLDEN container_v1 device_key {}", hex(device.key.as_bytes()));
    println!("GOLDEN container_v1 device_slot {}", device.slot_id);
    println!("GOLDEN container_v1 header {}", String::from_utf8_lossy(&container.to_bytes()[16..]).chars().take(1200).collect::<String>());

    // A whole vault file of version 1, with the sample vault and a device slot.
    let (bytes, state) = create_file("master", &sample_vault());
    let (bytes2, _state2, device2) =
        file::add_device(&bytes, &state, "Laptop", NOW + 5, &limits()).expect("device");
    put(&dir, "sample_v1.azvault", &bytes2);
    println!("GOLDEN sample_v1 data_key {}", hex(state.data_key.as_bytes()));
    println!("GOLDEN sample_v1 device_key {}", hex(device2.key.as_bytes()));
    println!("GOLDEN sample_v1 device_slot {}", device2.slot_id);

    // The earlier JSON vault file.
    let vault = sample_vault();
    let (envelope, vault_key) =
        Envelope::create(ID, &vault.name, "master", cheap(), &vault.to_json()).expect("sealed");
    put(&dir, "earlier.azkv", &envelope.to_bytes());
    println!("GOLDEN earlier vault_key {}", hex(vault_key.as_bytes()));
}
