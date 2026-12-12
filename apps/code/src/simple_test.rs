use super::*;

/// The runs of every line of `text`, each from the state the line above left.
fn run(lang: Lang, text: &str) -> Vec<Vec<CodeSpan>> {
    let mut state = State::default();
    let mut all = Vec::new();
    for line in text.split('\n') {
        let (spans, next) = lex_line(lang, state, line);
        all.push(spans);
        state = next;
    }
    all
}

fn kind_at(spans: &[CodeSpan], byte: usize) -> TokenKind {
    let byte = byte as u32;
    spans.iter().find(|s| s.start <= byte && byte < s.end).map_or(TokenKind::Plain, |s| s.kind)
}

/// The kind of the first occurrence of `word` in `line`.
fn kind_of_word(spans: &[CodeSpan], line: &str, word: &str) -> TokenKind {
    kind_at(spans, line.find(word).expect("the word is in the line"))
}

fn well_formed(text: &str, spans: &[CodeSpan]) {
    let mut at = 0;
    for s in spans {
        assert!(s.start < s.end && s.start >= at, "sorted and apart: {spans:?}");
        assert!(text.is_char_boundary(s.start as usize) && text.is_char_boundary(s.end as usize), "{spans:?} in {text:?}");
        at = s.end;
    }
    assert!(at as usize <= text.len(), "{spans:?} in {text:?}");
}

#[test]
fn a_file_is_known_by_its_name_and_for_helm_by_its_folder() {
    assert_eq!(Lang::for_path("Cargo.toml"), Some(Lang::Toml));
    assert_eq!(Lang::for_path("sub/Cargo.lock"), Some(Lang::Toml));
    assert_eq!(Lang::for_path("go.mod"), Some(Lang::GoMod));
    assert_eq!(Lang::for_path("a/b/go.work"), Some(Lang::GoMod));
    assert_eq!(Lang::for_path("Dockerfile"), Some(Lang::Dockerfile));
    assert_eq!(Lang::for_path("build/Dockerfile.dev"), Some(Lang::Dockerfile));
    assert_eq!(Lang::for_path("app.dockerfile"), Some(Lang::Dockerfile));
    assert_eq!(Lang::for_path("api/v1/service.proto"), Some(Lang::Proto));
    assert_eq!(Lang::for_path("chart/templates/deployment.yaml"), Some(Lang::Helm));
    assert_eq!(Lang::for_path("chart\\templates\\_helpers.tpl"), Some(Lang::Helm));
    assert_eq!(Lang::for_path("_helpers.tpl"), Some(Lang::Helm));
    assert_eq!(Lang::for_path("chart/values.yaml"), None, "plain YAML stays with the grammar of syntect");
    assert_eq!(Lang::for_path("main.rs"), None);
    assert_eq!(Lang::for_path("go.sum"), None);
    for lang in ALL {
        assert!(!lang.name().is_empty());
    }
}

#[test]
fn toml_has_tables_keys_strings_numbers_and_comments() {
    let text = "[package]\nname = \"azul\" # the crate\nversion = 1.5\nflags = [true, \"a\"]\ndate = 1979-05-27T07:32:00Z";
    let lines = run(Lang::Toml, text);
    let l: Vec<&str> = text.split('\n').collect();
    assert_eq!(kind_at(&lines[0], 0), TokenKind::Heading);
    assert_eq!(kind_at(&lines[0], 8), TokenKind::Heading);
    assert_eq!(kind_of_word(&lines[1], l[1], "name"), TokenKind::Tag);
    assert_eq!(kind_of_word(&lines[1], l[1], "="), TokenKind::Operator);
    assert_eq!(kind_of_word(&lines[1], l[1], "\"azul\""), TokenKind::StringLiteral);
    assert_eq!(kind_of_word(&lines[1], l[1], "# the"), TokenKind::Comment);
    assert_eq!(kind_of_word(&lines[2], l[2], "1.5"), TokenKind::Number);
    assert_eq!(kind_of_word(&lines[3], l[3], "true"), TokenKind::Constant);
    assert_eq!(kind_of_word(&lines[3], l[3], "\"a\""), TokenKind::StringLiteral);
    assert_eq!(kind_of_word(&lines[4], l[4], "1979"), TokenKind::Number);
    assert_eq!(kind_of_word(&lines[4], l[4], "07:32"), TokenKind::Number);
    for (line, spans) in l.iter().zip(&lines) {
        well_formed(line, spans);
    }
}

#[test]
fn toml_dotted_and_quoted_keys_and_inline_tables() {
    let l = "serde.version = 1\n\"quoted key\" = 'lit'\ndep = { path = \"../x\", optional = true }\n[[bin]]\n[target.'cfg(unix)'.dependencies]";
    let lines = run(Lang::Toml, l);
    let l: Vec<&str> = l.split('\n').collect();
    assert_eq!(kind_of_word(&lines[0], l[0], "serde.version"), TokenKind::Tag);
    assert_eq!(kind_of_word(&lines[1], l[1], "\"quoted key\""), TokenKind::Tag);
    assert_eq!(kind_of_word(&lines[1], l[1], "'lit'"), TokenKind::StringLiteral);
    assert_eq!(kind_of_word(&lines[2], l[2], "path"), TokenKind::Tag);
    assert_eq!(kind_of_word(&lines[2], l[2], "optional"), TokenKind::Tag);
    assert_eq!(kind_of_word(&lines[2], l[2], "true"), TokenKind::Constant);
    assert_eq!(kind_at(&lines[3], 0), TokenKind::Heading);
    assert_eq!(kind_of_word(&lines[4], l[4], "cfg"), TokenKind::Heading);
}

#[test]
fn a_toml_multi_line_string_carries_to_the_next_lines() {
    let lines = run(Lang::Toml, "text = \"\"\"\nline # not a comment\nend\"\"\"\nnext = 1");
    assert_eq!(kind_at(&lines[0], 8), TokenKind::StringLiteral);
    assert_eq!(kind_at(&lines[1], 0), TokenKind::StringLiteral);
    assert_eq!(kind_at(&lines[1], 7), TokenKind::StringLiteral, "the # is inside the string");
    assert_eq!(kind_at(&lines[2], 4), TokenKind::StringLiteral);
    assert_eq!(kind_at(&lines[3], 0), TokenKind::Tag, "the next line is colours again");
    assert_eq!(kind_at(&lines[3], 7), TokenKind::Number);
}

#[test]
fn an_array_element_that_looks_like_a_table_is_not_a_header() {
    let lines = run(Lang::Toml, "list = [\n  [1, 2],\n  [3, 4],\n]");
    assert_ne!(kind_at(&lines[1], 2), TokenKind::Heading, "{:?}", lines[1]);
    assert_eq!(kind_at(&lines[1], 3), TokenKind::Number);
}

#[test]
fn dockerfile_instructions_flags_variables_and_continued_lines() {
    let text = "# base\nFROM golang:1.22 AS build\nrun --mount=type=cache \\\n  go build -o /app \"$PKG\" ${OUT:-x}\nEXPOSE 8080\nCMD [\"/app\"]";
    let lines = run(Lang::Dockerfile, text);
    let l: Vec<&str> = text.split('\n').collect();
    assert_eq!(kind_at(&lines[0], 2), TokenKind::Comment);
    assert_eq!(kind_at(&lines[1], 0), TokenKind::Keyword);
    assert_eq!(kind_of_word(&lines[1], l[1], "AS"), TokenKind::Keyword);
    assert_eq!(kind_at(&lines[2], 0), TokenKind::Keyword, "instructions are read in any case");
    assert_eq!(kind_of_word(&lines[2], l[2], "--mount"), TokenKind::Attribute);
    assert_eq!(kind_of_word(&lines[3], l[3], "go"), TokenKind::Plain, "a continued line starts no instruction");
    assert_eq!(kind_of_word(&lines[3], l[3], "\"$PKG\""), TokenKind::StringLiteral);
    assert_eq!(kind_of_word(&lines[3], l[3], "${OUT"), TokenKind::Variable);
    assert_eq!(kind_at(&lines[4], 0), TokenKind::Keyword);
    assert_eq!(kind_of_word(&lines[4], l[4], "8080"), TokenKind::Number);
    assert_eq!(kind_of_word(&lines[5], l[5], "\"/app\""), TokenKind::StringLiteral);
}

#[test]
fn a_dockerfile_comment_inside_a_continued_command_keeps_the_continuation() {
    let lines = run(Lang::Dockerfile, "RUN a \\\n  # note\n  b\nCOPY . .");
    assert_eq!(kind_at(&lines[1], 4), TokenKind::Comment);
    assert_eq!(kind_at(&lines[2], 2), TokenKind::Plain, "b is still the command");
    assert_eq!(kind_at(&lines[3], 0), TokenKind::Keyword);
}

#[test]
fn go_mod_has_directives_versions_and_comments() {
    let text = "module example.com/app\n\ngo 1.22.3\n\nrequire (\n\tgolang.org/x/net v0.20.0 // indirect\n\tgithub.com/a/b v0.0.0-20240101-abcdef012345\n)\nreplace example.com/x => ../x";
    let lines = run(Lang::GoMod, text);
    let l: Vec<&str> = text.split('\n').collect();
    assert_eq!(kind_at(&lines[0], 0), TokenKind::Keyword);
    assert_eq!(kind_at(&lines[0], 10), TokenKind::Plain);
    assert_eq!(kind_of_word(&lines[2], l[2], "go"), TokenKind::Keyword);
    assert_eq!(kind_of_word(&lines[2], l[2], "1.22.3"), TokenKind::Number);
    assert_eq!(kind_of_word(&lines[4], l[4], "require"), TokenKind::Keyword);
    assert_eq!(kind_of_word(&lines[4], l[4], "("), TokenKind::Punctuation);
    assert_eq!(kind_of_word(&lines[5], l[5], "golang"), TokenKind::Plain);
    assert_eq!(kind_of_word(&lines[5], l[5], "v0.20.0"), TokenKind::Number);
    assert_eq!(kind_of_word(&lines[5], l[5], "// indirect"), TokenKind::Comment);
    assert_eq!(kind_of_word(&lines[6], l[6], "v0.0.0-2024"), TokenKind::Number);
    assert_eq!(kind_of_word(&lines[8], l[8], "replace"), TokenKind::Keyword);
    assert_eq!(kind_of_word(&lines[8], l[8], "=>"), TokenKind::Operator);
}

#[test]
fn proto_has_keywords_types_numbers_strings_and_block_comments() {
    let text = "syntax = \"proto3\";\n/* a\n b */ message Foo {\n  repeated string names = 1;\n  Bar bar = 2; // c\n  google.protobuf.Timestamp at = 3;\n  STATE_ONE = 0;\n}\nrpc Get(Req) returns (Resp);";
    let lines = run(Lang::Proto, text);
    let l: Vec<&str> = text.split('\n').collect();
    assert_eq!(kind_at(&lines[0], 0), TokenKind::Keyword);
    assert_eq!(kind_of_word(&lines[0], l[0], "\"proto3\""), TokenKind::StringLiteral);
    assert_eq!(kind_at(&lines[1], 3), TokenKind::Comment);
    assert_eq!(kind_at(&lines[2], 1), TokenKind::Comment, "the block goes on");
    assert_eq!(kind_of_word(&lines[2], l[2], "message"), TokenKind::Keyword);
    assert_eq!(kind_of_word(&lines[2], l[2], "Foo"), TokenKind::Type);
    assert_eq!(kind_of_word(&lines[3], l[3], "repeated"), TokenKind::Keyword);
    assert_eq!(kind_of_word(&lines[3], l[3], "string"), TokenKind::Type);
    assert_eq!(kind_of_word(&lines[3], l[3], "names"), TokenKind::Plain);
    assert_eq!(kind_of_word(&lines[3], l[3], "1"), TokenKind::Number);
    assert_eq!(kind_of_word(&lines[4], l[4], "Bar"), TokenKind::Type);
    assert_eq!(kind_of_word(&lines[4], l[4], "// c"), TokenKind::Comment);
    assert_eq!(kind_of_word(&lines[5], l[5], "google"), TokenKind::Type);
    assert_eq!(kind_of_word(&lines[6], l[6], "STATE_ONE"), TokenKind::Constant);
    assert_eq!(kind_of_word(&lines[8], l[8], "rpc"), TokenKind::Keyword);
    assert_eq!(kind_of_word(&lines[8], l[8], "Get"), TokenKind::Function);
    assert_eq!(kind_of_word(&lines[8], l[8], "returns"), TokenKind::Keyword);
}

#[test]
fn helm_colours_actions_inside_yaml_and_in_strings() {
    let text = "image: \"{{ .Values.image }}:{{ .Chart.Version | quote }}\"\nname: {{ include \"app.name\" . }}\n{{- if .Values.on }}\nreplicas: 3\n{{- end }}\n# plain comment";
    let lines = run(Lang::Helm, text);
    let l: Vec<&str> = text.split('\n').collect();
    assert_eq!(kind_of_word(&lines[0], l[0], "image"), TokenKind::Tag);
    assert_eq!(kind_of_word(&lines[0], l[0], "{{"), TokenKind::Macro);
    assert_eq!(kind_of_word(&lines[0], l[0], ".Values.image"), TokenKind::Variable);
    assert_eq!(kind_of_word(&lines[0], l[0], ":{{"), TokenKind::StringLiteral);
    assert_eq!(kind_of_word(&lines[0], l[0], "quote"), TokenKind::Function);
    assert_eq!(kind_of_word(&lines[1], l[1], "include"), TokenKind::Function);
    assert_eq!(kind_of_word(&lines[1], l[1], "\"app.name\""), TokenKind::StringLiteral);
    assert_eq!(kind_of_word(&lines[2], l[2], "if"), TokenKind::Keyword);
    assert_eq!(kind_of_word(&lines[3], l[3], "replicas"), TokenKind::Tag);
    assert_eq!(kind_of_word(&lines[3], l[3], "3"), TokenKind::Number);
    assert_eq!(kind_of_word(&lines[4], l[4], "end"), TokenKind::Keyword);
    assert_eq!(kind_at(&lines[5], 0), TokenKind::Comment);
    for (line, spans) in l.iter().zip(&lines) {
        well_formed(line, spans);
    }
}

#[test]
fn a_helm_comment_and_an_action_can_go_over_several_lines() {
    let text = "{{/*\nA helper.\n*/}}\n{{- define \"a\" -}}\nx: {{ printf\n  \"%s\" .Values.v }}\ny: 1";
    let lines = run(Lang::Helm, text);
    assert_eq!(kind_at(&lines[0], 0), TokenKind::Macro);
    assert_eq!(kind_at(&lines[0], 2), TokenKind::Comment);
    assert_eq!(kind_at(&lines[1], 3), TokenKind::Comment);
    assert_eq!(kind_at(&lines[2], 0), TokenKind::Comment);
    assert_eq!(kind_at(&lines[2], 3), TokenKind::Macro, "the }} closes it");
    assert_eq!(kind_at(&lines[3], 4), TokenKind::Keyword);
    assert_eq!(kind_at(&lines[5], 3), TokenKind::StringLiteral, "the action went on");
    assert_eq!(kind_at(&lines[6], 0), TokenKind::Tag, "and the next line is YAML again");
}

#[test]
fn the_state_after_a_line_is_equal_when_nothing_is_left_open() {
    for lang in ALL {
        let (_, a) = lex_line(lang, State::default(), "key = 1");
        let (_, b) = lex_line(lang, State::default(), "other: 2");
        assert_eq!(a, b, "{lang:?}: a plain line leaves the plain state");
    }
    let (_, open) = lex_line(Lang::Proto, State::default(), "/* open");
    assert_ne!(open, State::default());
    let (_, closed) = lex_line(Lang::Proto, open, "end */");
    assert_eq!(closed, State::default());
}

#[test]
fn no_line_breaks_a_character_or_runs_forever() {
    let samples = [
        "é = \"ü€\" # ö",
        "\"unterminated é",
        "'''é",
        "FROM é AS ü \\",
        "{{ \"é\" }} é: {{",
        "message É { string ü = 1; /* é",
        "[é]",
        "}}{{-",
        "\\",
        "\"\\",
        "'",
        "$",
        "${",
        "--",
        "{{/*",
        "💥 = 💥",
        "",
    ];
    for lang in ALL {
        for text in samples {
            let (spans, _) = lex_line(lang, State::default(), text);
            well_formed(text, &spans);
        }
    }
}

#[test]
fn a_very_long_line_is_coloured_to_the_limit_only() {
    let text = format!("key = \"{}\"", "é".repeat(MAX_LINE));
    let (spans, _) = lex_line(Lang::Toml, State::default(), &text);
    well_formed(&text, &spans);
    assert!(spans.last().is_some_and(|s| s.end as usize <= MAX_LINE));
}
