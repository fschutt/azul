//! A boot partition as the build of the image makes it: FAT32 with `/azlin/node.json` and `/boot/limine/limine.conf`.

use azlin_proto::node_json::MOST;

/// As the partition in [`super::image`], in sectors. A cluster is one sector here.
pub const SECTORS: usize = 6111;
const S: usize = 512;
const BEFORE_TABLES: usize = 32;
const TABLE: usize = 48;
/// The sector of the first cluster, which has the number 2.
const CLUSTERS: usize = BEFORE_TABLES + 2 * TABLE;
/// The settings lie in two pieces, so that a program that takes them for one is found out.
pub const NODE: [u32; 8] = [10, 11, 12, 13, 20, 21, 22, 23];
pub const MENU: [u32; 8] = [30, 31, 32, 33, 34, 35, 36, 37];
const OLD: [u32; 1] = [40];
/// The menu that the image really has.
pub const LIMINE: &str = include_str!(concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/../../image/limine.conf"
));

pub struct Esp(pub Vec<u8>);

fn entry(name: &str, kind: u8, first: u32, bytes: usize) -> [u8; 32] {
    let mut entry = [0; 32];
    entry[..11].copy_from_slice(name.as_bytes());
    entry[11] = kind;
    entry[20..22].copy_from_slice(&u16::to_le_bytes((first >> 16) as u16));
    entry[26..28].copy_from_slice(&u16::to_le_bytes(first as u16));
    entry[28..32].copy_from_slice(&u32::to_le_bytes(bytes as u32));
    entry
}

/// The entries of a long name: 13 letters each, the last piece first.
fn long(name: &str) -> Vec<[u8; 32]> {
    let mut units: Vec<u16> = name.encode_utf16().chain([0]).collect();
    units.resize(units.len().div_ceil(13) * 13, 0xffff);
    let mut entries: Vec<[u8; 32]> = units
        .chunks_exact(13)
        .enumerate()
        .map(|(at, units)| {
            let mut entry = [0; 32];
            entry[0] = at as u8 + 1;
            entry[11] = 0x0f;
            for (unit, place) in units.iter().zip(
                [1..11, 14..26, 28..32]
                    .into_iter()
                    .flat_map(|places| places.step_by(2)),
            ) {
                entry[place..place + 2].copy_from_slice(&unit.to_le_bytes());
            }
            entry
        })
        .collect();
    entries.last_mut().unwrap()[0] |= 0x40;
    entries.reverse();
    entries
}

impl Esp {
    pub fn new() -> Esp {
        let mut esp = Esp(vec![0; SECTORS * S]);
        let head = &mut esp.0[..S];
        head[11..13].copy_from_slice(&512_u16.to_le_bytes());
        head[13] = 1;
        head[14..16].copy_from_slice(&(BEFORE_TABLES as u16).to_le_bytes());
        head[16] = 2;
        head[32..36].copy_from_slice(&(SECTORS as u32).to_le_bytes());
        head[36..40].copy_from_slice(&(TABLE as u32).to_le_bytes());
        head[44..48].copy_from_slice(&2_u32.to_le_bytes());
        head[71..82].copy_from_slice(b"AZLINESP   ");
        head[82..90].copy_from_slice(b"FAT32   ");
        head[510..].copy_from_slice(&[0x55, 0xaa]);
        for folder in 2..6 {
            esp.chain(&[folder]);
        }
        for file in [&NODE[..], &MENU, &OLD] {
            esp.chain(file);
        }
        esp.folder(
            2,
            &[
                entry("AZLINESP   ", 0x08, 0, 0),
                entry("AZLIN      ", 0x10, 3, 0),
                entry("BOOT       ", 0x10, 4, 0),
            ],
        );
        let mut gone = entry("NODE~1  JSO", 0x20, 40, MOST);
        gone[0] = 0xe5;
        let mut settings = vec![entry(".          ", 0x10, 3, 0), gone];
        settings.extend(long("node.json.before"));
        settings.push(entry("NODE~2  BEF", 0x20, 40, 5));
        settings.extend(long("node.json"));
        settings.push(entry("NODE~1  JSO", 0x20, NODE[0], MOST));
        esp.folder(3, &settings);
        esp.folder(4, &[entry("LIMINE     ", 0x10, 5, 0)]);
        let mut menu = long("limine.conf");
        menu.push(entry("LIMINE~1CON", 0x20, MENU[0], MOST));
        esp.folder(5, &menu);
        esp.put(&OLD, b"older");
        esp.put(&NODE, &[b' '; MOST]);
        let mut text = LIMINE.as_bytes().to_vec();
        text.resize(MOST, b'\n');
        esp.put(&MENU, &text);
        esp
    }

    /// Sets the number of a cluster in both tables.
    pub fn set(&mut self, cluster: u32, next: u32) {
        for table in 0..2 {
            let at = (BEFORE_TABLES + table * TABLE) * S + cluster as usize * 4;
            self.0[at..at + 4].copy_from_slice(&next.to_le_bytes());
        }
    }

    fn chain(&mut self, clusters: &[u32]) {
        for (at, cluster) in clusters.iter().enumerate() {
            self.set(
                *cluster,
                clusters.get(at + 1).copied().unwrap_or(0x0fff_ffff),
            );
        }
    }

    fn folder(&mut self, cluster: u32, entries: &[[u8; 32]]) {
        self.put(&[cluster], &entries.concat());
    }

    /// Where a cluster begins, from the start of the partition.
    pub fn at(cluster: u32) -> usize {
        (CLUSTERS + cluster as usize - 2) * S
    }

    pub fn put(&mut self, clusters: &[u32], bytes: &[u8]) {
        for (cluster, piece) in clusters.iter().zip(bytes.chunks(S)) {
            self.0[Esp::at(*cluster)..][..piece.len()].copy_from_slice(piece);
        }
    }

    pub fn read(&self, clusters: &[u32]) -> Vec<u8> {
        clusters
            .iter()
            .flat_map(|cluster| self.0[Esp::at(*cluster)..][..S].to_vec())
            .collect()
    }
}
