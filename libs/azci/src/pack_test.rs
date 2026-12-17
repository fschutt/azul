use std::io::Write;

use super::*;
use crate::scratch::Scratch;

fn folder(name: &str) -> Scratch {
    let folder = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join(format!("../../target/azci-pack-{name}-{}", std::process::id()));
    fs::create_dir_all(&folder).unwrap();
    Scratch::new(folder)
}

/// A file of text that packs well, in `folder`.
fn program(folder: &Path) -> (PathBuf, Vec<u8>) {
    let plain: Vec<u8> = (0..30_000u32)
        .flat_map(|n| format!("(func $f{} (result i32) i32.const {})\n", n % 311, n % 17).into_bytes())
        .collect();
    let file = folder.join("program.wasm");
    fs::write(&file, &plain).unwrap();
    (file, plain)
}

fn args(parts: &[&str]) -> Vec<String> {
    parts.iter().map(|p| p.to_string()).collect()
}

fn unpacked(file: &Path, encoding: Encoding) -> Vec<u8> {
    let mut out = Vec::new();
    encoding::decode_into(encoding, fs::File::open(file).unwrap(), &mut out).unwrap();
    out
}

#[test]
fn a_packed_tool_unpacks_to_the_file_and_the_line_names_digest_size_and_encoding() {
    let folder = folder("both");
    let (file, plain) = program(&folder);
    for encoding in [Encoding::Zstd, Encoding::Azc1, Encoding::Identity] {
        let out = folder.join(format!("{}.bin", encoding.name()));
        let packed = pack(&file, &out, &Packing::standard(encoding)).unwrap();
        assert_eq!(packed.digest, replicate::sha384_of(&file).unwrap());
        assert_eq!(packed.stored, fs::metadata(&out).unwrap().len());
        assert_eq!(
            packed.line(),
            format!("{} {} {}", packed.digest, packed.stored, encoding.name())
        );
        assert_eq!(unpacked(&out, encoding), plain);
        if encoding == Encoding::Identity {
            assert_eq!(packed.stored, plain.len() as u64);
        } else {
            assert!(packed.stored < plain.len() as u64 / 2, "{}: {}", encoding.name(), packed.stored);
        }
    }
    // nothing but the three files is left behind
    let mut names: Vec<String> = fs::read_dir(&folder)
        .unwrap()
        .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
        .collect();
    names.sort();
    assert_eq!(names, ["azc1.bin", "identity.bin", "program.wasm", "zstd.bin"]);
}

#[test]
fn the_line_has_three_words_for_upload_to_read() {
    let folder = folder("line");
    let (file, _) = program(&folder);
    let out = folder.join("out.bin");
    let packed = pack(&file, &out, &Packing::standard(Encoding::Zstd)).unwrap();
    let line = packed.line();
    let mut parts = line.split_whitespace();
    assert!(parts.next().unwrap().starts_with("sha384:"));
    assert_eq!(parts.next().unwrap().parse::<u64>().unwrap(), packed.stored);
    assert_eq!(parts.next(), Some("zstd"));
    assert_eq!(parts.next(), None);
}

#[test]
fn the_command_reads_its_flags_and_prints_the_line() {
    let folder = folder("command");
    let (file, plain) = program(&folder);
    let out = folder.join("out.bin");
    let (file_arg, out_arg) = (file.display().to_string(), out.display().to_string());
    command(&args(&[&file_arg, "--encoding", "azc1", "--out", &out_arg, "--level", "5"])).unwrap();
    assert_eq!(unpacked(&out, Encoding::Azc1), plain);
    command(&args(&["--out", &out_arg, "--encoding", "zstd", &file_arg, "--window-log", "20", "--level", "3"]))
        .unwrap();
    assert_eq!(unpacked(&out, Encoding::Zstd), plain);
}

#[test]
fn a_command_that_is_not_understood_says_the_usage() {
    let folder = folder("usage");
    let (file, _) = program(&folder);
    let (file, out) = (file.display().to_string(), folder.join("out.bin").display().to_string());
    for wrong in [
        args(&[]),
        args(&[&file]),
        args(&[&file, "--encoding", "zstd"]),
        args(&["--encoding", "zstd", "--out", &out]),
        args(&[&file, &file, "--encoding", "zstd", "--out", &out]),
        args(&[&file, "--encoding", "zstd", "--out", &out, "--speed", "fast"]),
        args(&[&file, "--encoding", "zstd", "--out"]),
    ] {
        let why = command(&wrong).unwrap_err();
        assert!(why.starts_with("usage: azci tool pack"), "{wrong:?}: {why}");
    }
    assert!(!Path::new(&out).exists());
}

#[test]
fn an_unknown_encoding_a_level_and_a_window_out_of_range_are_refused_by_name() {
    let folder = folder("range");
    let (file, _) = program(&folder);
    let (file, out) = (file.display().to_string(), folder.join("out.bin").display().to_string());
    let base = [file.as_str(), "--out", out.as_str()];
    let with = |more: &[&str]| args(&[&base[..], more].concat());
    assert!(command(&with(&["--encoding", "lz4"])).unwrap_err().contains("lz4"));
    assert!(command(&with(&["--encoding", "zstd", "--level", "23"])).unwrap_err().contains("23"));
    assert!(command(&with(&["--encoding", "zstd", "--level", "fast"])).unwrap_err().contains("fast"));
    assert!(command(&with(&["--encoding", "azc1", "--level", "20"])).unwrap_err().contains("20"));
    assert!(command(&with(&["--encoding", "zstd", "--window-log", "28"])).unwrap_err().contains("28"));
    assert!(command(&with(&["--encoding", "azc1", "--window-log", "20"])).unwrap_err().contains("zstd"));
    assert!(!Path::new(&out).exists());
}

#[test]
fn a_file_that_is_missing_empty_or_the_output_itself_is_refused() {
    let folder = folder("files");
    let (file, _) = program(&folder);
    let how = Packing::standard(Encoding::Zstd);
    let why = pack(&folder.join("nothing.wasm"), &folder.join("out.bin"), &how).unwrap_err();
    assert!(why.contains("nothing.wasm"), "{why}");
    let why = pack(&folder, &folder.join("out.bin"), &how).unwrap_err();
    assert!(why.contains("not a file"), "{why}");
    let empty = folder.join("empty.wasm");
    fs::File::create(&empty).unwrap().flush().unwrap();
    assert!(pack(&empty, &folder.join("out.bin"), &how).unwrap_err().contains("empty"));
    assert!(pack(&file, &file, &how).unwrap_err().contains("the file itself"));
    assert!(!folder.join("out.bin").exists());
}

#[test]
fn a_second_pack_replaces_the_output() {
    let folder = folder("again");
    let (file, plain) = program(&folder);
    let out = folder.join("out.bin");
    pack(&file, &out, &Packing::standard(Encoding::Azc1)).unwrap();
    pack(&file, &out, &Packing::standard(Encoding::Zstd)).unwrap();
    assert_eq!(unpacked(&out, Encoding::Zstd), plain);
}

/// About half a megabyte of text that packs well.
fn payload() -> Vec<u8> {
    (0..20_000u32)
        .flat_map(|n| format!("line {} of a program, number {}\n", n % 977, n % 13).into_bytes())
        .collect()
}

fn decoded(encoding: Encoding, stored: &[u8]) -> Result<Vec<u8>, String> {
    let mut out = Vec::new();
    encoding::decode_into(encoding, stored, &mut out)?;
    Ok(out)
}

#[test]
fn what_is_packed_unpacks_to_the_plain_bytes() {
    let plain = payload();
    let len = plain.len() as u64;
    let cases = [
        Packing::standard(Encoding::Azc1),
        Packing::standard(Encoding::Zstd),
        Packing { encoding: Encoding::Zstd, level: 3, window_log: None },
        Packing { encoding: Encoding::Zstd, level: 19, window_log: Some(18) },
        Packing { encoding: Encoding::Azc1, level: 3, window_log: None },
        Packing { encoding: Encoding::Identity, level: 1, window_log: None },
    ];
    for how in cases {
        let mut stored = Vec::new();
        encode_into(&how, len, &plain[..], &mut stored).unwrap();
        assert_eq!(decoded(how.encoding, &stored).unwrap(), plain, "{how:?}");
        if how.encoding != Encoding::Identity {
            assert!(stored.len() < plain.len() / 2, "{how:?}");
        }
    }
}

#[test]
fn a_level_or_a_window_out_of_range_is_refused() {
    let plain = payload();
    let mut stored = Vec::new();
    let cases = [
        Packing { encoding: Encoding::Zstd, level: 0, window_log: None },
        Packing { encoding: Encoding::Zstd, level: 23, window_log: None },
        Packing { encoding: Encoding::Azc1, level: 20, window_log: None },
        Packing { encoding: Encoding::Zstd, level: 19, window_log: Some(28) },
        Packing { encoding: Encoding::Zstd, level: 19, window_log: Some(9) },
        Packing { encoding: Encoding::Azc1, level: 19, window_log: Some(20) },
    ];
    for how in cases {
        let why = encode_into(&how, plain.len() as u64, &plain[..], &mut stored).unwrap_err();
        assert!(!why.is_empty(), "{how:?}");
    }
    assert!(stored.is_empty());
}
