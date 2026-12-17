use super::*;

#[test]
fn the_pinned_version_is_the_one_that_is_printed() {
    let manifest = include_str!("../Cargo.toml");
    assert!(manifest.contains(&format!("full_moon = {{ version = \"={FULL_MOON_VERSION}\"")), "{manifest}");
    let line = version_line();
    assert!(line.starts_with("luajit-syntax 0.1.0 (full_moon 3.2.0"), "{line}");
    assert_eq!(run(&["-v".to_string()]), Ok(Some(line)));
}

#[test]
fn a_file_of_luajit_source_parses() {
    let good = [
        "local x = 1\nreturn x",
        "goto done\n::done::",
        "local a = 0x10 + 1LL + 2ULL + 3i + 1e3",
        "local ffi = require('ffi')\nffi.cdef[[ int puts(const char *s); ]]\nffi.C.puts('hi')",
        "#!/usr/bin/env luajit\nprint('shebang')",
        "local t = { a = 1, [2] = 'b', f = function(...) return select('#', ...) end }",
        "",
    ];
    for source in good {
        assert_eq!(check("x.lua", source), Ok(()), "{source}");
    }
}

#[test]
fn a_file_with_a_syntax_error_names_the_line_and_says_why() {
    let why = check("snippet.lua", "local x = 1\nlocal y = \nlocal z = 3\n").unwrap_err();
    assert!(why.starts_with("luajit: snippet.lua:"), "{why}");
    let line: usize = why["luajit: snippet.lua:".len()..].split(':').next().unwrap().parse().unwrap();
    assert!((2..=3).contains(&line), "{why}");
    assert!(why.len() > "luajit: snippet.lua:3: ".len(), "{why}");
    let why = check("a.lua", "if x then\nprint(1)\n").unwrap_err();
    assert!(why.starts_with("luajit: a.lua:"), "{why}");
    assert!(check("b.lua", "x = = 2").is_err());
    assert!(check("c.lua", "for i = 1 do end").is_err());
}

#[test]
fn tokens_after_the_last_statement_are_reported_at_their_line() {
    assert_eq!(check("d.lua", "return return"), Err("luajit: d.lua:1: '<eof>' expected near 'return'".to_string()));
    assert_eq!(check("e.lua", "return 1 return 2"), Err("luajit: e.lua:1: '<eof>' expected near 'return'".to_string()));
    let why = check("f.lua", "local x = 1\nreturn x\n\n-- note\nprint(x)\n").unwrap_err();
    assert!(why.starts_with("luajit: f.lua:5: "), "{why}");
    // a comment, spaces and line breaks after the last statement are part of a good file
    assert_eq!(check("h.lua", "return 1 -- done\n\n--[[ end ]]\n   \n"), Ok(()));
    assert_eq!(check("i.lua", "return 1;\n"), Ok(()));
}

#[test]
fn hex_floats_are_read_as_luajit_reads_them() {
    for source in [
        "return 0x1p4",
        "return 0x1.8p1",
        "return 0X1P-2, 0xA.8p+3, 0x.8, 0x1.",
        "local a = 0x1p4 + 0x10LL + 0xFFULL + 0x1e5\nreturn a",
        "local b = 2\r\nreturn 0x1p4\r\n",
    ] {
        assert_eq!(check("x.lua", source), Ok(()), "{source:?}");
    }
    // the padding keeps every length and every line
    for (source, padded) in [
        ("0x1p4", "0x000"),
        ("0x1.8p1", "0x00000"),
        ("0xA.8p+3", "0x000000"),
        ("x = 0x1p4 + 1", "x = 0x000 + 1"),
        ("a0x1p4", "a0x1p4"),
        ("0x10LL", "0x10LL"),
        ("0x1e5", "0x1e5"),
        ("1e+5 + 0x1p+4", "1e+5 + 0x0000"),
    ] {
        assert_eq!(pad_hex_floats(source), padded, "{source}");
    }
    // strings and comments keep their bytes
    for source in [
        "local s = '0x1p4' .. \"0x1.8\"",
        "-- 0x1p4\nlocal t = 1",
        "--[==[ 0x1p4\n0x1.8 ]==] local u = [[ 0x1p4 ]]",
        "local s = 'it\\'s 0x1p4' local t = 0x1p4",
        "#!/usr/bin/env luajit -- 0x1p4 's\nlocal x = 1",
    ] {
        let padded = pad_hex_floats(source);
        assert_eq!(padded.len(), source.len(), "{source}");
        assert_eq!(padded.matches('\n').count(), source.matches('\n').count(), "{source}");
    }
    assert_eq!(pad_hex_floats("local s = '0x1p4' .. \"0x1.8\""), "local s = '0x1p4' .. \"0x1.8\"");
    assert_eq!(pad_hex_floats("-- 0x1p4\nlocal t = 1"), "-- 0x1p4\nlocal t = 1");
    assert_eq!(pad_hex_floats("--[==[ 0x1p4\n0x1.8 ]==] local u = [[ 0x1p4 ]]"), "--[==[ 0x1p4\n0x1.8 ]==] local u = [[ 0x1p4 ]]");
    assert_eq!(pad_hex_floats("local s = 'it\\'s 0x1p4' local t = 0x1p4"), "local s = 'it\\'s 0x1p4' local t = 0x000");
    assert_eq!(pad_hex_floats("#!/usr/bin/env luajit 0x1p4 's\nreturn 0x1p4"), "#!/usr/bin/env luajit 0x1p4 's\nreturn 0x000");
}

#[test]
fn a_hex_float_in_a_file_with_an_error_keeps_the_line_of_the_error() {
    let why = check("k.lua", "local a = 0x1p4\nlocal b = 0x1.8p1\nlocal c = = 3\n").unwrap_err();
    assert!(why.starts_with("luajit: k.lua:3:"), "{why}");
}

#[test]
fn scope_checks_of_the_code_generator_are_left_to_luajit() {
    assert_eq!(check("l.lua", "break"), Ok(()));
    assert_eq!(check("m.lua", "goto missing"), Ok(()));
}

#[test]
fn the_arguments_of_luajit_are_taken_and_others_get_the_usage() {
    let place = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("target").join("luajit-syntax-test");
    fs::create_dir_all(&place).unwrap();
    let good = place.join("good.lua");
    let bad = place.join("bad.lua");
    fs::write(&good, "local x = 1\nreturn x\n").unwrap();
    fs::write(&bad, "local x = \n").unwrap();
    let (good_text, bad_text) = (good.display().to_string(), bad.display().to_string());
    // luajit -bl FILE, with the output file of luajit or alone
    assert_eq!(run(&["-bl".to_string(), good_text.clone()]), Ok(Some(format!("luajit-syntax: {good_text} parses"))));
    assert_eq!(run(&["-bl".to_string(), good_text.clone(), "/dev/null".to_string()]), Ok(Some(format!("luajit-syntax: {good_text} parses"))));
    let why = run(&["-bl".to_string(), bad_text.clone(), "/dev/null".to_string()]).unwrap_err();
    assert!(why.starts_with(&format!("luajit: {bad_text}:")), "{why}");
    let why = run(&["-bl".to_string(), place.join("missing.lua").display().to_string()]).unwrap_err();
    assert!(why.starts_with("luajit: cannot open ") && why.contains("missing.lua"), "{why}");
    for args in [vec![], vec!["-p".to_string(), good_text.clone()], vec!["-bl".to_string()], vec![good_text]] {
        let why = run(&args).unwrap_err();
        assert!(why.starts_with("usage: luajit-syntax -bl FILE [OUTPUT]"), "{args:?}: {why}");
    }
    // a file of other bytes is read with the replacement character
    let bytes = place.join("bytes.lua");
    fs::write(&bytes, b"local s = '\xff\xfe'\nreturn s\n").unwrap();
    assert!(run(&["-bl".to_string(), bytes.display().to_string()]).unwrap().unwrap().ends_with(" parses"));
    let _ = fs::remove_dir_all(&place);
}

#[test]
fn a_relative_path_is_joined_to_the_working_folder_that_bash_sets() {
    use std::ffi::OsStr;
    assert_eq!(join_pwd("a.lua", Some(OsStr::new("/w"))), PathBuf::from("/w/a.lua"));
    assert_eq!(join_pwd("/abs/a.lua", Some(OsStr::new("/w"))), PathBuf::from("/abs/a.lua"));
    assert_eq!(join_pwd("a.lua", None), PathBuf::from("a.lua"));
    assert_eq!(join_pwd("a.lua", Some(OsStr::new("relative"))), PathBuf::from("a.lua"));
    // this build is not WASI: the path stays as it is
    assert_eq!(open_path("a.lua"), PathBuf::from("a.lua"));
}

/// `operands` operands joined with `..`: a chain that LuaJIT reads, and that the parser of full_moon reads up to its depth.
fn concat_chain(operands: usize) -> String {
    format!("local s = {}\nreturn s\n", vec!["'a'"; operands].join(" .. "))
}

/// `depth` parentheses around a number.
fn parenthesized(depth: usize) -> String {
    format!("return {}1{}\n", "(".repeat(depth), ")".repeat(depth))
}

#[test]
fn a_valid_file_nested_over_the_parser_depth_is_named_as_not_checked_with_its_limit() {
    // below the depth: the chain and the nest parse
    assert_eq!(check("short.lua", &concat_chain(20)), Ok(()));
    assert_eq!(check("short.lua", &parenthesized(20)), Ok(()));
    // 70 operands of `..` and 65 parentheses are valid LuaJIT and pass the depth of the parser
    for (name, source) in [("chain.lua", concat_chain(70)), ("nest.lua", parenthesized(65))] {
        let why = check(name, &source).unwrap_err();
        assert!(why.starts_with(&format!("luajit-syntax: {name}:1: the parser stops at 64 nested levels")), "{why}");
        assert!(why.contains("full_moon 3.2.0") && why.contains("LuaJIT reads up to 200") && why.contains("the file is not checked"), "{why}");
        assert_eq!(exit_status(&why), 3);
    }
    // a syntax error keeps its line and the status 1, also in a deep file
    let why = check("bad.lua", "local a = = 1\n").unwrap_err();
    assert!(why.starts_with("luajit: bad.lua:1:"), "{why}");
    assert_eq!(exit_status(&why), 1);
    assert_eq!(exit_status(&usage()), 1);
}

#[test]
fn a_source_file_over_its_limit_is_named_before_it_is_read() {
    let place = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("target").join("luajit-syntax-limit");
    fs::create_dir_all(&place).unwrap();
    let file = place.join("big.lua");
    fs::write(&file, "return 1\n").unwrap();
    let shown = file.display().to_string();
    assert_eq!(read_source(&file, &shown, 9).unwrap(), b"return 1\n");
    let why = read_source(&file, &shown, 8).unwrap_err();
    assert!(why.starts_with(&format!("luajit-syntax: {shown} is longer than 8 bytes, the limit of this tool for a source file")), "{why}");
    assert_eq!(exit_status(&why), 3);
    // the limit of a run is 64 MiB; a sparse file one byte longer is refused from its length
    fs::File::create(&file).unwrap().set_len(MAX_SOURCE_BYTES + 1).unwrap();
    let why = run(&["-bl".to_string(), shown.clone()]).unwrap_err();
    assert!(why.contains("longer than 67108864 bytes"), "{why}");
    let _ = fs::remove_dir_all(&place);
}
