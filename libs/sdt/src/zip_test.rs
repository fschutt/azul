use super::*;

fn limits() -> Limits {
    Limits::default()
}

fn crc_of(data: &[u8]) -> u32 {
    let mut crc = Crc::new();
    crc.update(data);
    crc.sum()
}

/// One entry of a hand-made zip file. Every field can be set to something the reader has to refuse.
#[derive(Clone)]
struct Raw {
    name: String,
    data: Vec<u8>,
    method: u16,
    flags: u16,
    crc: u32,
    unpacked: u32,
    packed: u32,
    local_extra: Vec<u8>,
    central_extra: Vec<u8>,
    comment: Vec<u8>,
    attrs: u32,
    made_by: u16,
    local_name: Option<String>,
    local_flags: Option<u16>,
    local_crc: Option<u32>,
    gap_before: usize,
    offset_shift: i64,
}

fn raw(name: &str, data: &[u8]) -> Raw {
    Raw {
        name: name.to_string(),
        data: data.to_vec(),
        method: 0,
        flags: FLAG_UTF8,
        crc: crc_of(data),
        unpacked: data.len() as u32,
        packed: data.len() as u32,
        local_extra: Vec::new(),
        central_extra: Vec::new(),
        comment: Vec::new(),
        attrs: MODE_FILE,
        made_by: MADE_BY_UNIX | 20,
        local_name: None,
        local_flags: None,
        local_crc: None,
        gap_before: 0,
        offset_shift: 0,
    }
}

fn deflated(name: &str, data: &[u8]) -> Raw {
    let packed = deflate_bytes(data).unwrap();
    Raw { method: 8, packed: packed.len() as u32, data: packed, unpacked: data.len() as u32, crc: crc_of(data), ..raw(name, data) }
}

fn assemble(entries: &[Raw], end_comment: &[u8], after: &[u8]) -> Vec<u8> {
    let mut out: Vec<u8> = Vec::new();
    let mut central: Vec<(usize, &Raw)> = Vec::new();
    for entry in entries {
        out.extend(std::iter::repeat_n(0u8, entry.gap_before));
        central.push((out.len(), entry));
        let name = entry.local_name.clone().unwrap_or_else(|| entry.name.clone());
        out.extend_from_slice(&LOCAL_SIG.to_le_bytes());
        out.extend_from_slice(&20u16.to_le_bytes());
        out.extend_from_slice(&entry.local_flags.unwrap_or(entry.flags).to_le_bytes());
        out.extend_from_slice(&entry.method.to_le_bytes());
        out.extend_from_slice(&DOS_TIME.to_le_bytes());
        out.extend_from_slice(&DOS_DATE.to_le_bytes());
        out.extend_from_slice(&entry.local_crc.unwrap_or(entry.crc).to_le_bytes());
        out.extend_from_slice(&entry.packed.to_le_bytes());
        out.extend_from_slice(&entry.unpacked.to_le_bytes());
        out.extend_from_slice(&(name.len() as u16).to_le_bytes());
        out.extend_from_slice(&(entry.local_extra.len() as u16).to_le_bytes());
        out.extend_from_slice(name.as_bytes());
        out.extend_from_slice(&entry.local_extra);
        out.extend_from_slice(&entry.data);
    }
    let cd_offset = out.len();
    for (offset, entry) in &central {
        out.extend_from_slice(&CENTRAL_SIG.to_le_bytes());
        out.extend_from_slice(&entry.made_by.to_le_bytes());
        out.extend_from_slice(&20u16.to_le_bytes());
        out.extend_from_slice(&entry.flags.to_le_bytes());
        out.extend_from_slice(&entry.method.to_le_bytes());
        out.extend_from_slice(&DOS_TIME.to_le_bytes());
        out.extend_from_slice(&DOS_DATE.to_le_bytes());
        out.extend_from_slice(&entry.crc.to_le_bytes());
        out.extend_from_slice(&entry.packed.to_le_bytes());
        out.extend_from_slice(&entry.unpacked.to_le_bytes());
        out.extend_from_slice(&(entry.name.len() as u16).to_le_bytes());
        out.extend_from_slice(&(entry.central_extra.len() as u16).to_le_bytes());
        out.extend_from_slice(&(entry.comment.len() as u16).to_le_bytes());
        out.extend_from_slice(&0u16.to_le_bytes());
        out.extend_from_slice(&0u16.to_le_bytes());
        out.extend_from_slice(&entry.attrs.to_le_bytes());
        out.extend_from_slice(&((*offset as i64 + entry.offset_shift) as u32).to_le_bytes());
        out.extend_from_slice(entry.name.as_bytes());
        out.extend_from_slice(&entry.central_extra);
        out.extend_from_slice(&entry.comment);
    }
    let cd_size = out.len() - cd_offset;
    out.extend_from_slice(&EOCD_SIG.to_le_bytes());
    out.extend_from_slice(&0u16.to_le_bytes());
    out.extend_from_slice(&0u16.to_le_bytes());
    out.extend_from_slice(&(entries.len() as u16).to_le_bytes());
    out.extend_from_slice(&(entries.len() as u16).to_le_bytes());
    out.extend_from_slice(&(cd_size as u32).to_le_bytes());
    out.extend_from_slice(&(cd_offset as u32).to_le_bytes());
    out.extend_from_slice(&(end_comment.len() as u16).to_le_bytes());
    out.extend_from_slice(end_comment);
    out.extend_from_slice(after);
    out
}

fn base() -> Vec<Raw> {
    vec![raw("sdt.toml", b"format = 2\n"), raw("sdt.sig", b"sig\n"), raw("files/a.txt", b"alpha"), raw("files/b.txt", b"bravo")]
}

fn with(extra: Vec<Raw>) -> Vec<Raw> {
    let mut entries = base();
    entries.extend(extra);
    entries
}

fn code_of(bytes: &[u8]) -> (&'static str, String) {
    let error = open(&bytes.to_vec(), &limits()).unwrap_err();
    (error.code, error.detail)
}

fn refused(entries: &[Raw], code: &str, part: &str) {
    let (got, detail) = code_of(&assemble(entries, b"", b""));
    assert_eq!(got, code, "{detail}");
    assert!(detail.contains(part), "{part:?} is not in {detail:?}");
}

fn written(entries: &[(&str, &[u8], Compress)]) -> Vec<u8> {
    let mut writer = ZipWriter::new(Vec::new(), &limits());
    for (name, data, how) in entries {
        writer.add(name, data, *how).unwrap();
    }
    writer.finish().unwrap().0
}

#[test]
fn what_the_writer_writes_the_reader_reads_back_byte_for_byte() {
    let text = "hello hello hello hello hello hello hello hello ".repeat(40);
    let entries: [(&str, &[u8], Compress); 6] = [
        ("sdt.toml", b"format = 2\n", Compress::Smallest),
        ("sdt.sig", b"sig\n", Compress::Stored),
        ("files/a.html", text.as_bytes(), Compress::Deflate),
        ("files/b.bin", &[7u8; 10], Compress::Stored),
        ("files/empty", b"", Compress::Smallest),
        ("variants/br/a.html", b"brotli bytes", Compress::Stored),
    ];
    let bytes = written(&entries);
    assert_eq!(bytes, written(&entries), "the same entries give the same bytes");
    let index = open(&bytes, &limits()).unwrap();
    assert_eq!(index.entries.len(), 6);
    assert_eq!(index.entries[2].method, Method::Deflate);
    assert!(index.entries[2].packed < index.entries[2].unpacked);
    assert_eq!(index.entries[3].method, Method::Stored);
    for (entry, (name, data, _)) in index.entries.iter().zip(entries) {
        assert_eq!(entry.name, name);
        assert_eq!(read_all(&bytes, entry, &limits()).unwrap(), data, "{name}");
    }
    assert_eq!(index.find("files/b.bin").map(|entry| entry.unpacked), Some(10));
    assert_eq!(index.find("sdt.sig").map(|entry| entry.part), Some(Part::Sig));
    assert!(index.find("files/none").is_none());
    assert_eq!((le16(&bytes, 10), le16(&bytes, 12)), (DOS_TIME, DOS_DATE), "every entry is dated 1980-01-01 00:00");
}

#[test]
fn smallest_keeps_a_file_stored_that_deflate_does_not_shrink() {
    // Bytes of a xorshift generator: no repeat and no skew that deflate could use.
    let mut state = 0x9e37_79b9_7f4a_7c15u64;
    let noise: Vec<u8> = (0..4000)
        .map(|_| {
            state ^= state << 13;
            state ^= state >> 7;
            state ^= state << 17;
            (state >> 24) as u8
        })
        .collect();
    let bytes = written(&[("sdt.toml", b"x", Compress::Stored), ("sdt.sig", b"y", Compress::Stored), ("files/noise", &noise, Compress::Smallest), ("files/zeros", &[0u8; 4000], Compress::Smallest)]);
    let index = open(&bytes, &limits()).unwrap();
    assert_eq!(index.find("files/noise").unwrap().method, Method::Stored);
    assert_eq!(index.find("files/zeros").unwrap().method, Method::Deflate);
}

#[test]
fn the_writer_refuses_what_the_reader_would() {
    let mut writer = ZipWriter::new(Vec::new(), &limits());
    assert_eq!(writer.add("files/a", b"x", Compress::Stored).unwrap_err().code, "sdt-zip-order", "the first entry is sdt.toml");
    writer.add("sdt.toml", b"x", Compress::Stored).unwrap();
    assert_eq!(writer.add("files/a", b"x", Compress::Stored).unwrap_err().code, "sdt-zip-order", "the second entry is sdt.sig");
    writer.add("sdt.sig", b"x", Compress::Stored).unwrap();
    writer.add("files/b", b"x", Compress::Stored).unwrap();
    assert_eq!(writer.add("files/a", b"x", Compress::Stored).unwrap_err().code, "sdt-zip-order", "names rise");
    assert_eq!(writer.add("files/b", b"x", Compress::Stored).unwrap_err().code, "sdt-zip-order", "a name is written once");
    assert_eq!(writer.add("files/c/../d", b"x", Compress::Stored).unwrap_err().code, "sdt-zip-name");
    assert_eq!(writer.add("files/dir/", b"", Compress::Stored).unwrap_err().code, "sdt-zip-folder");
    assert_eq!(ZipWriter::new(Vec::new(), &limits()).finish().unwrap_err().code, "sdt-zip-order");
}

#[test]
fn two_names_that_fold_to_one_are_refused_by_both_sides() {
    let mut writer = ZipWriter::new(Vec::new(), &limits());
    writer.add("sdt.toml", b"x", Compress::Stored).unwrap();
    writer.add("sdt.sig", b"x", Compress::Stored).unwrap();
    writer.add("files/Logo.png", b"x", Compress::Stored).unwrap();
    assert_eq!(writer.add("files/logo.png", b"x", Compress::Stored).unwrap_err().code, "sdt-zip-twin");
    refused(&with(vec![raw("files/z/Logo.png", b"1"), raw("files/z/logo.png", b"2")]), "sdt-zip-twin", "one name on a disk that folds case");
}

#[test]
fn an_entry_name_has_the_shape_the_format_has() {
    for (name, code, part) in [
        ("/files/a", "sdt-zip-name", "absolute"),
        ("C:/x", "sdt-zip-name", "drive letter"),
        ("other/a", "sdt-zip-name", "none of"),
        ("files/a\\b", "sdt-zip-name", "backslash"),
        ("files/../x", "sdt-zip-name", "refused"),
        ("files/./x", "sdt-zip-name", "refused"),
        ("files//x", "sdt-zip-name", "refused"),
        ("files/a\u{0}b", "sdt-zip-name", "control"),
        ("files/a\u{7}b", "sdt-zip-name", "control"),
        ("files/e\u{301}", "sdt-zip-name", "normal form"),
        ("variants/lz/a", "sdt-zip-name", "br, gzip and zstd"),
        ("variants/br", "sdt-zip-name", "names no file"),
        ("files/dir/", "sdt-zip-folder", "folder"),
    ] {
        refused(&with(vec![raw(name, b"x")]), code, part);
    }
    let long = format!("files/{}", "a".repeat(256));
    refused(&with(vec![raw(&long, b"x")]), "sdt-zip-name", "255 bytes");
}

#[test]
fn a_name_that_is_not_utf8_is_refused() {
    let mut bytes = assemble(&with(vec![raw("files/zz", b"x")]), b"", b"");
    let mut hits = 0;
    for at in 0..bytes.len() - 7 {
        if &bytes[at..at + 8] == b"files/zz" {
            bytes[at + 6] = 0xff;
            hits += 1;
        }
    }
    assert_eq!(hits, 2, "the name is in the local header and in the directory");
    assert_eq!(code_of(&bytes).0, "sdt-zip-name");
}

#[test]
fn a_path_over_path_bytes_and_a_file_over_entries_name_their_setting() {
    let long = format!("files/{}/{}", vec!["d".repeat(200); 10].join("/"), "e".repeat(45));
    let (code, detail) = code_of(&assemble(&with(vec![raw(&long, b"x")]), b"", b""));
    assert_eq!(code, "sdt-too-large");
    assert!(detail.contains("path-bytes") && detail.contains("most the format allows") && detail.contains("shorten the folder names"), "{detail}");
    let tight = Limits { entries: 2, ..limits() };
    let bytes = assemble(&with(vec![raw("files/c.txt", b"x")]), b"", b"");
    let error = open(&bytes, &tight).unwrap_err();
    assert_eq!(error.code, "sdt-too-large");
    assert!(error.detail.contains("--limit entries=") && error.detail.contains("exclude files in [package]"), "{error}");
}

#[test]
fn encryption_and_other_flags_and_methods_are_refused_naming_the_entry() {
    let mut encrypted = base();
    encrypted[2].flags |= 1;
    refused(&encrypted, "sdt-zip-encrypted", "files/a.txt is encrypted");
    let mut aes = base();
    aes[2].method = 99;
    refused(&aes, "sdt-zip-encrypted", "files/a.txt");
    let mut descriptor = base();
    descriptor[2].flags |= 8;
    refused(&descriptor, "sdt-zip-descriptor", "data descriptor");
    let mut flag = base();
    flag[2].flags |= 0x0002;
    refused(&flag, "sdt-zip-flags", "only bit 11");
    let mut no_utf8 = base();
    no_utf8[2].flags = 0;
    refused(&no_utf8, "sdt-zip-flags", "flag bit 11");
    let mut bzip = base();
    bzip[2].method = 12;
    refused(&bzip, "sdt-zip-method", "method 12");
    let mut bytes = assemble(&base(), b"", b"");
    let central = bytes.windows(4).rposition(|w| w == CENTRAL_SIG.to_le_bytes()).unwrap();
    bytes[central + 6] = 99;
    assert_eq!(code_of(&bytes).0, "sdt-zip-version");
}

#[test]
fn links_folders_devices_and_reparse_points_are_refused() {
    let mut link = base();
    link[2].attrs = 0o120_777 << 16;
    refused(&link, "sdt-zip-link", "symbolic link");
    let mut device = base();
    device[2].attrs = 0o060_644 << 16;
    refused(&device, "sdt-zip-link", "device");
    let mut folder = base();
    folder[2].attrs = 0o040_755 << 16;
    refused(&folder, "sdt-zip-folder", "folder");
    let mut dos_folder = base();
    dos_folder[2].made_by = 20;
    dos_folder[2].attrs = 0x10;
    refused(&dos_folder, "sdt-zip-folder", "marked as a folder");
    let mut reparse = base();
    reparse[2].made_by = 10 << 8;
    reparse[2].attrs = 0x400;
    refused(&reparse, "sdt-zip-link", "reparse point");
}

#[test]
fn a_comment_an_extra_field_and_trailing_bytes_are_refused() {
    let mut comment = base();
    comment[2].comment = b"hi".to_vec();
    refused(&comment, "sdt-zip-comment", "comment");
    assert_eq!(code_of(&assemble(&base(), b"zip comment", b"")).0, "sdt-zip-end", "a comment after the end record moves the end record away from the end of the file");
    assert_eq!(code_of(&assemble(&base(), b"", b"tail")).0, "sdt-zip-end");
    let mut extra = base();
    extra[2].central_extra = vec![0x55, 0x54, 0x00, 0x00];
    refused(&extra, "sdt-zip-extra", "0x5455");
    let mut stray = base();
    stray[2].central_extra = [1u16.to_le_bytes().to_vec(), 8u16.to_le_bytes().to_vec(), vec![0; 8]].concat();
    refused(&stray, "sdt-zip-zip64", "needs 0 bytes");
    let mut local = base();
    local[2].local_extra = vec![0xca, 0xfe, 0, 0];
    refused(&local, "sdt-zip-extra", "extra field");
}

#[test]
fn the_entries_follow_one_another_without_a_gap_or_an_overlap() {
    let mut gap = base();
    gap[3].gap_before = 5;
    refused(&gap, "sdt-zip-layout", "unused bytes");
    let mut overlap = base();
    overlap[3].offset_shift = -10;
    refused(&overlap, "sdt-zip-layout", "overlaps");
    let mut elsewhere = base();
    elsewhere[3].offset_shift = 3;
    refused(&elsewhere, "sdt-zip-layout", "unused bytes");
}

#[test]
fn a_local_header_that_differs_from_the_directory_is_refused() {
    let mut name = base();
    name[2].local_name = Some("files/x.txt".to_string());
    refused(&name, "sdt-zip-header", "its name");
    let mut flags = base();
    flags[2].local_flags = Some(FLAG_UTF8 | 4);
    refused(&flags, "sdt-zip-header", "its flags");
    let mut crc = base();
    crc[2].local_crc = Some(1);
    refused(&crc, "sdt-zip-header", "its checksum");
}

#[test]
fn the_order_of_the_entries_is_the_order_of_the_packager() {
    refused(&[raw("sdt.sig", b"s"), raw("sdt.toml", b"t")], "sdt-zip-order", "first entry");
    refused(&[raw("sdt.toml", b"t"), raw("files/a", b"x"), raw("sdt.sig", b"s")], "sdt-zip-order", "second entry");
    refused(&with(vec![raw("files/b.txt", b"x")]), "sdt-zip-order", "twice");
    refused(&with(vec![raw("files/0", b"x")]), "sdt-zip-order", "sorts later");
    refused(&[raw("sdt.toml", b"t")], "sdt-zip-order", "1 entries");
    refused(&with(vec![raw("variants/br/a.txt", b"x"), raw("files/c.txt", b"x")]), "sdt-zip-order", "files/c.txt");
}

#[test]
fn a_deflate_stream_is_counted_while_it_is_inflated() {
    let data = vec![b'a'; 5000];
    let mut lying = deflated("files/a.txt", &data);
    lying.unpacked = 10;
    let bytes = assemble(&[raw("sdt.toml", b"t"), raw("sdt.sig", b"s"), lying], b"", b"");
    let index = open(&bytes, &limits()).unwrap();
    let error = read_all(&bytes, &index.entries[2], &limits()).unwrap_err();
    assert_eq!(error.code, "sdt-zip-data", "{error}");
    assert!(error.detail.contains("more than the 10 bytes its header says"), "{error}");
    let mut short = deflated("files/a.txt", &data);
    short.unpacked = 6000;
    let bytes = assemble(&[raw("sdt.toml", b"t"), raw("sdt.sig", b"s"), short], b"", b"");
    let index = open(&bytes, &limits()).unwrap();
    assert!(read_all(&bytes, &index.entries[2], &limits()).unwrap_err().detail.contains("unpacks to 5000 bytes"));
}

#[test]
fn a_header_that_lies_about_the_size_cannot_make_the_reader_write_more_than_the_cap() {
    let data = vec![b'a'; 3000];
    let mut lying = deflated("files/a.txt", &data);
    lying.unpacked = 100;
    let bytes = assemble(&[raw("sdt.toml", b"t"), raw("sdt.sig", b"s"), lying], b"", b"");
    let tight = Limits { entry_bytes: 100, ..limits() };
    let index = open(&bytes, &tight).unwrap();
    let mut seen = 0usize;
    let error = read_entry(&bytes, &index.entries[2], &tight, &mut |chunk| {
        seen += chunk.len();
        Ok(())
    })
    .unwrap_err();
    assert_eq!(error.code, "sdt-too-large");
    assert!(error.detail.contains("entry-bytes"), "{error}");
    assert_eq!(seen, 0, "the sink got no byte past the cap");
}

#[test]
fn a_wrong_checksum_and_bytes_after_the_end_of_the_stream_are_refused() {
    let mut wrong = raw("files/a.txt", b"alpha");
    wrong.crc ^= 1;
    wrong.local_crc = Some(wrong.crc);
    let bytes = assemble(&[raw("sdt.toml", b"t"), raw("sdt.sig", b"s"), wrong], b"", b"");
    let index = open(&bytes, &limits()).unwrap();
    assert_eq!(read_all(&bytes, &index.entries[2], &limits()).unwrap_err().code, "sdt-zip-crc");
    let mut extra = deflated("files/a.txt", b"hello hello hello");
    let real = extra.data.len();
    extra.data.extend_from_slice(b"junk");
    extra.packed = (real + 4) as u32;
    let bytes = assemble(&[raw("sdt.toml", b"t"), raw("sdt.sig", b"s"), extra], b"", b"");
    let index = open(&bytes, &limits()).unwrap();
    assert!(read_all(&bytes, &index.entries[2], &limits()).unwrap_err().detail.contains("after the end of its deflate data"));
    let mut garbage = raw("files/a.txt", b"not deflate at all");
    garbage.method = 8;
    let bytes = assemble(&[raw("sdt.toml", b"t"), raw("sdt.sig", b"s"), garbage], b"", b"");
    let index = open(&bytes, &limits()).unwrap();
    assert_eq!(read_all(&bytes, &index.entries[2], &limits()).unwrap_err().code, "sdt-zip-data");
}

#[test]
fn the_sizes_of_the_entries_are_added_before_the_first_entry_is_read() {
    // S1 of the scan of 2026-12-17: 40 entries of 64 MiB each are 2.5 GiB. The sum is refused from the headers, with the setting.
    let mut entries = vec![raw("sdt.toml", b"t"), raw("sdt.sig", b"s")];
    for n in 0..40 {
        let mut entry = deflated(&format!("files/f{n:04}"), b"x");
        entry.packed = 1024 * 1024;
        entry.unpacked = 64 * 1024 * 1024;
        entries.push(entry);
    }
    let tight = Limits { unpacked_bytes: 1024 * 1024 * 1024, ..limits() };
    let error = open(&assemble(&entries, b"", b""), &tight).unwrap_err();
    assert_eq!(error.code, "sdt-too-large", "{error}");
    assert!(error.detail.contains("unpacked-bytes") && error.detail.contains("--limit unpacked-bytes="), "{error}");
}

#[test]
fn an_entry_over_the_ratio_names_the_ratio_and_the_way_out() {
    let mut entry = deflated("files/db/dump.sql", b"x");
    entry.unpacked = 5 * 1024 * 1024;
    let bytes = assemble(&[raw("sdt.toml", b"t"), raw("sdt.sig", b"s"), entry], b"", b"");
    let error = open(&bytes, &limits()).unwrap_err();
    assert_eq!(error.code, "sdt-too-large");
    assert!(error.detail.starts_with("files/db/dump.sql packs "), "{error}");
    assert!(error.detail.contains("the limit of ratio is 100") && error.detail.contains("--limit ratio=") && error.detail.contains("store the file as it is"), "{error}");
    let mut small = deflated("files/small.txt", b"x");
    small.unpacked = 900 * 1024;
    let bytes = assemble(&[raw("sdt.toml", b"t"), raw("sdt.sig", b"s"), small], b"", b"");
    assert!(open(&bytes, &limits()).is_ok(), "an entry under 1 MiB unpacked is exempt");
}

#[test]
fn one_entry_over_entry_bytes_and_a_meta_over_meta_bytes_name_their_settings() {
    let mut big = raw("files/data/big.bin", b"x");
    big.unpacked = 200 * 1024 * 1024;
    big.method = 8;
    let bytes = assemble(&[raw("sdt.toml", b"t"), raw("sdt.sig", b"s"), big], b"", b"");
    let error = open(&bytes, &limits()).unwrap_err();
    assert_eq!(error.detail, "files/data/big.bin unpacks to more than 128 MiB, the limit of entry-bytes: raise it with --limit entry-bytes=200m");
    let bytes = assemble(&[raw("sdt.toml", &vec![b'#'; 2000]), raw("sdt.sig", b"s")], b"", b"");
    let tight = Limits { meta_bytes: 1000, ..limits() };
    let error = open(&bytes, &tight).unwrap_err();
    assert!(error.detail.contains("--limit meta-bytes="), "{error}");
}

#[test]
fn the_file_size_and_the_entry_count_are_checked_before_the_directory_is_read() {
    let bytes = assemble(&base(), b"", b"");
    let tiny = Limits { container_bytes: 100, ..limits() };
    let error = open(&bytes, &tiny).unwrap_err();
    assert!(error.detail.contains("container-bytes") && error.detail.contains("--limit container-bytes="), "{error}");
    assert_eq!(open(&b"PK".to_vec(), &limits()).unwrap_err().code, "sdt-zip-short");
    let mut many = bytes.clone();
    let end = many.len() - EOCD_LEN;
    many[end + 8..end + 10].copy_from_slice(&60_000u16.to_le_bytes());
    many[end + 10..end + 12].copy_from_slice(&60_000u16.to_le_bytes());
    let few = Limits { entries: 1000, ..limits() };
    let error = open(&many, &few).unwrap_err();
    assert_eq!(error.code, "sdt-too-large");
    assert!(error.detail.contains("entries"), "{error}");
}

#[test]
fn zip64_fields_that_are_larger_than_the_file_and_a_directory_outside_it_are_refused() {
    let mut huge = base();
    huge[2].packed = MAX32;
    huge[2].unpacked = MAX32;
    huge[2].central_extra = [1u16.to_le_bytes().to_vec(), 16u16.to_le_bytes().to_vec(), (1u64 << 40).to_le_bytes().to_vec(), (1u64 << 40).to_le_bytes().to_vec()].concat();
    huge[2].local_extra = huge[2].central_extra.clone();
    let (code, detail) = code_of(&assemble(&huge, b"", b""));
    assert!(["sdt-too-large", "sdt-zip-layout"].contains(&code), "{code}: {detail}");
    let mut no_field = base();
    no_field[2].packed = MAX32;
    refused(&no_field, "sdt-zip-zip64", "no ZIP64 field");
    let mut bytes = assemble(&base(), b"", b"");
    let end = bytes.len() - EOCD_LEN;
    bytes[end + 16..end + 20].copy_from_slice(&5000u32.to_le_bytes());
    assert_eq!(open(&bytes, &limits()).unwrap_err().code, "sdt-zip-directory");
    let mut wide = assemble(&base(), b"", b"");
    let end = wide.len() - EOCD_LEN;
    wide[end + 10..end + 12].copy_from_slice(&MAX16.to_le_bytes());
    assert_eq!(open(&wide, &limits()).unwrap_err().code, "sdt-zip-zip64", "an end record that asks for ZIP64 in a file with no ZIP64 records");
}

#[test]
fn a_file_with_many_entries_uses_zip64_and_is_read_back() {
    let mut writer = ZipWriter::new(Vec::new(), &limits());
    writer.add("sdt.toml", b"t", Compress::Stored).unwrap();
    writer.add("sdt.sig", b"s", Compress::Stored).unwrap();
    for n in 0..70_000u32 {
        writer.add(&format!("files/f{n:06}"), b"x", Compress::Stored).unwrap();
    }
    let bytes = writer.finish().unwrap().0;
    let end = bytes.len() - EOCD_LEN;
    assert_eq!(le16(&bytes, end + 10), MAX16, "more than 65,535 entries: the end record points to the ZIP64 records");
    let index = open(&bytes, &limits()).unwrap();
    assert_eq!(index.entries.len(), 70_002);
    assert_eq!(read_all(&bytes, index.find("files/f069999").unwrap(), &limits()).unwrap(), b"x");
}

#[test]
fn a_zip_comment_longer_than_the_file_and_a_second_local_header_are_refused() {
    let mut bytes = assemble(&base(), b"", b"");
    let end = bytes.len() - EOCD_LEN;
    bytes[end + 20..end + 22].copy_from_slice(&5000u16.to_le_bytes());
    assert_eq!(open(&bytes, &limits()).unwrap_err().code, "sdt-zip-comment");
    let mut doubled = base();
    doubled[2].gap_before = LOCAL_FIXED + 9;
    refused(&doubled, "sdt-zip-layout", "unused bytes");
}

#[test]
fn the_variants_and_the_variant_names_are_told_apart() {
    assert_eq!(Variant::from_dir("gzip"), Some(Variant::Gzip));
    assert_eq!(Variant::from_dir("deflate"), None);
    let limits = limits();
    assert_eq!(classify("files/a/b.html", &limits).unwrap(), (Part::File, "/a/b.html".to_string()));
    assert_eq!(classify("variants/zstd/a/b.html", &limits).unwrap(), (Part::Variant(Variant::Zstd), "/a/b.html".to_string()));
    assert_eq!(classify("sdt.toml", &limits).unwrap().0, Part::Meta);
}

/// The names are read before the signature: a file of 512 MiB that is all names took over 2 GiB of memory.
#[test]
fn names_that_no_list_of_digests_can_hold_are_refused_before_they_are_read() {
    let names: Vec<String> = ["a", "b", "c", "d"].iter().map(|letter| format!("files/{}", letter.repeat(400))).collect();
    let entries: Vec<Raw> = [raw("sdt.toml", b"t"), raw("sdt.sig", b"s")].into_iter().chain(names.iter().map(|name| raw(name, b"x"))).collect();
    let bytes = assemble(&entries, b"", b"");
    let error = open(&bytes, &Limits { meta_bytes: 1000, ..limits() }).unwrap_err();
    assert!(error.detail.contains("--limit meta-bytes=") && error.detail.contains("lists each of them"), "{error}");
    assert_eq!(open(&bytes, &limits()).unwrap().entries.len(), 6);
}
