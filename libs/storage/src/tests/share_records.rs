//! What the owner of a drive sees of its links: a record beside each share, sealed with the drive's key.

use std::sync::Arc;

use super::mem_bucket::MemBucket;
use crate::{
    crypto::{
        share::{manifest_key, SHARES_PREFIX},
        DriveKey, ShareKey,
    },
    encrypted::{EncryptedDrive, MemoryIndex},
    ops::list_all,
    share_records::{all, keep, record_key, RECORD_MAX},
    sharing::{list_shares, revoke_all_shares, revoke_share, share},
    Drive,
};

fn drive_on(bucket: &Arc<MemBucket>, key: DriveKey) -> EncryptedDrive<Arc<MemBucket>> {
    EncryptedDrive::new(Arc::clone(bucket), key, Arc::new(MemoryIndex::new()))
}

#[test]
fn only_the_drive_reads_what_it_kept_of_its_links() {
    let bucket = Arc::new(MemBucket::new());
    let key = DriveKey::generate().unwrap();
    let drive = drive_on(&bucket, key.clone());
    let (one, two) = (ShareKey::generate().unwrap().id(), ShareKey::generate().unwrap().id());
    keep(&drive, &one, b"the taxes of 2025").unwrap();
    keep(&drive, &two, b"photos").unwrap();
    let sealed = bucket.object(&record_key(&one)).unwrap();
    assert!(!sealed.windows(5).any(|window| window == b"taxes"));

    let read = |drive: &EncryptedDrive<Arc<MemBucket>>| {
        let mut found: Vec<_> = all(drive).unwrap().into_iter().map(|(id, record)| (id, record.to_vec())).collect();
        found.sort_by(|a, b| a.1.cmp(&b.1));
        found
    };
    assert_eq!(read(&drive), [(two, b"photos".to_vec()), (one, b"the taxes of 2025".to_vec())]);
    // Another device of the drive, and somebody else's.
    assert_eq!(read(&drive_on(&bucket, key)).len(), 2);
    assert!(read(&drive_on(&bucket, DriveKey::generate().unwrap())).is_empty());
    // One record in the place of another is none, and rubbish keeps nobody from the others.
    bucket.put(&record_key(&two), &sealed).unwrap();
    bucket.put(&format!("{SHARES_PREFIX}{}.own", "ab".repeat(16)), b"rubbish").unwrap();
    bucket.put(&format!("{SHARES_PREFIX}{}.own", "cd".repeat(16)), &vec![0; RECORD_MAX + 2048]).unwrap();
    assert_eq!(read(&drive), [(one, b"the taxes of 2025".to_vec())]);
}

#[test]
fn a_record_goes_with_its_link() {
    let bucket = Arc::new(MemBucket::new());
    let drive = drive_on(&bucket, DriveKey::generate().unwrap());
    drive.put("a.txt", b"a").unwrap();
    let made = [0; 2].map(|_| share(&drive, &["a.txt"], None, None, None).unwrap().id);
    for id in &made {
        keep(&drive, id, b"x").unwrap();
    }
    assert_eq!(list_shares(&bucket).unwrap().len(), 2, "a record is no share");
    revoke_share(&bucket, &made[0]).unwrap();
    assert_eq!(all(&drive).unwrap().len(), 1);
    // Also one whose share is gone already.
    bucket.delete(&manifest_key(&made[1])).unwrap();
    revoke_all_shares(&bucket).unwrap();
    assert!(all(&drive).unwrap().is_empty());
    assert!(list_all(&bucket, SHARES_PREFIX).unwrap().is_empty());
}
