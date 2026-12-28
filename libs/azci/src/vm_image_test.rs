use super::*;

/// The few lines of a kernel that find a file by its path, for the images that [`write`] makes.
struct Image(Vec<u8>);

impl Image {
    fn number(&self, at: usize, bytes: usize) -> u64 {
        (0..bytes).rev().fold(0, |sum, byte| sum << 8 | u64::from(self.0[at + byte]))
    }

    fn inode(&self, number: u64) -> usize {
        self.number(1024 + 40, 4) as usize * BLOCK as usize + (number * NUMBER) as usize
    }

    fn data(&self, number: u64) -> &[u8] {
        let at = self.inode(number);
        let (size, block) = (self.number(at + 8, 8) as usize, self.number(at + 16, 4) as usize);
        &self.0[block * BLOCK as usize..][..size]
    }

    /// The names of a folder with the number and the kind of each.
    fn folder(&self, number: u64) -> Vec<(String, u64, u8)> {
        let mut out = Vec::new();
        for block in self.data(number).chunks(BLOCK as usize) {
            let half = |at: usize| usize::from(u16::from_le_bytes([block[at], block[at + 1]]));
            let count = half(8) / 12;
            for entry in 0..count {
                let end = if entry + 1 < count { half((entry + 1) * 12 + 8) } else { block.len() };
                let name = block[half(entry * 12 + 8)..end].split(|byte| *byte == 0).next().unwrap();
                out.push((String::from_utf8(name.to_vec()).unwrap(), u64::from_le_bytes(block[entry * 12..][..8].try_into().unwrap()), block[entry * 12 + 10]));
            }
        }
        out
    }

    fn find(&self, path: &str) -> (u64, u8) {
        path.split('/').fold((self.number(1024 + 14, 2), 2), |(at, _), name| self.folder(at).into_iter().find(|(there, ..)| there == name).map(|(_, number, kind)| (number, kind)).unwrap())
    }
}

#[test]
fn every_file_is_found_again_as_it_was() {
    use std::os::unix::fs::PermissionsExt;
    let base = std::env::temp_dir().join(format!("azci-image-{}", std::process::id()));
    let from = base.join("from");
    fs::create_dir_all(from.join("many")).unwrap();
    let large: Vec<u8> = (0..10_000u32).map(|number| (number % 251) as u8).collect();
    fs::write(from.join("large"), &large).unwrap();
    fs::write(from.join("empty"), "").unwrap();
    fs::set_permissions(from.join("large"), fs::Permissions::from_mode(0o4755)).unwrap();
    fs::hard_link(from.join("large"), from.join("second name")).unwrap();
    std::os::unix::fs::symlink("/etc/passwd", from.join("link")).unwrap();
    // a folder over some blocks
    for number in 0..900 {
        fs::write(from.join(format!("many/a-name-that-takes-some-room-{number}")), number.to_string()).unwrap();
    }
    let to = base.join("image");
    write(&from, &to).unwrap();
    let image = Image(fs::read(&to).unwrap());
    assert_eq!((image.number(1024, 4), image.0.len() as u64), (u64::from(MAGIC), image.number(1024 + 36, 4) * BLOCK));
    let (number, kind) = image.find("large");
    assert_eq!((image.data(number), kind), (large.as_slice(), 1));
    // the mode without the bit that gives rights, the owner, and the two names
    let at = image.inode(number);
    assert_eq!((image.number(at + 4, 2), image.number(at + 24, 4), image.number(at + 44, 4)), (0o100_755, 1000, 2));
    assert_eq!(image.find("second name").0, number);
    assert_eq!(image.data(image.find("link").0), b"/etc/passwd");
    assert_eq!(image.data(image.find("many/a-name-that-takes-some-room-777").0), b"777");
    assert!(image.data(image.find("empty").0).is_empty());
    // the kernel looks for a name by halves: they have to be in order
    let names: Vec<String> = image.folder(image.find("many").0).into_iter().map(|(name, ..)| name).collect();
    assert!(names.len() == 902 && names.is_sorted());
    // an image that is there is not written over
    assert!(write(&from, &to).is_err());
    fs::remove_dir_all(&base).unwrap();
}
