use super::{super::usage::USAGE, *};

fn argv(s: &str) -> Vec<String> {
    s.split_whitespace().map(String::from).collect()
}

/// X-DELTA-SYNC6-3: the erase of the old versions needs both words; one alone is refused with the
/// sentence that says what it does, and a plain `reencrypt` erases nothing.
#[test]
fn x_delta_sync6_3_the_erase_of_old_versions_needs_both_words() {
    let none = Args::parse(&argv("reencrypt")).unwrap();
    assert!(!erase_old_versions_asked(&none).unwrap());
    let yes_only = Args::parse(&argv("reencrypt --yes")).unwrap();
    assert!(!erase_old_versions_asked(&yes_only).unwrap());
    let both = Args::parse(&argv("reencrypt --erase-old-versions --yes")).unwrap();
    assert!(erase_old_versions_asked(&both).unwrap());
    let alone = Args::parse(&argv("reencrypt --erase-old-versions")).unwrap();
    let refused = erase_old_versions_asked(&alone).unwrap_err().to_string();
    assert!(refused.contains("for good") && refused.contains("--yes"), "{refused}");
    assert!(USAGE.contains("--erase-old-versions"), "the usage offers it");
}

/// X-DELTA-SYNC7-2: what `azdrive cloud reencrypt` prints, in the order it happened. The pass's own line comes
/// first and says how many files could not be read; the sentence that nothing was erased comes after it;
/// and a refused erase is a failed command (`ok: false`), not a success a script could take for erased
/// old versions. The erase's own rules are the kit's (`erase_old_versions` refuses on `failed > 0`).
#[test]
fn x_delta_sync7_2_reencrypt_says_the_damaged_files_first_and_then_that_nothing_was_erased() {
    use azul_storage::{
        meta::reclaim::{ReclaimMode, ReclaimReport},
        rotation::ReencryptState,
    };

    let mut state = ReencryptState::new(0);
    state.done = 4;
    state.failed = 1;
    let refused = String::from(
        "nothing was erased from drive d_1: 1 file could not be read in the re-encryption; its \
         older versions may be the only readable copies and are kept",
    );
    let (value, text) = reencrypt_output("d_1", true, &state, Some(Err(refused.clone())));
    let lines: Vec<&str> = text.lines().collect();
    assert_eq!(lines.len(), 2, "{text}");
    assert!(
        lines[0].contains("4 files in new objects")
            && lines[0].contains("1 damaged ones left as they were"),
        "the damaged count comes first: {text}"
    );
    assert_eq!(lines[1], refused, "then what became of the erase: {text}");
    assert_eq!(
        value["ok"],
        json!(false),
        "a refused erase fails the command"
    );
    assert_eq!(value["erased"]["refused"], json!(refused));
    assert_eq!(value["failed"], json!(1));

    // An erase that ran is the report's line, and the command went well.
    state.failed = 0;
    let report = ReclaimReport::none(ReclaimMode::Delete);
    let (value, text) = reencrypt_output("d_1", true, &state, Some(Ok(report.clone())));
    assert_eq!(value["ok"], json!(true));
    assert_eq!(value["erased"]["objects"], json!(report.deleted));
    assert!(
        text.lines().nth(1) == Some(report.line().as_str()),
        "{text}"
    );
    // No erase asked: the pass's line alone.
    let (value, text) = reencrypt_output("d_1", true, &state, None);
    assert_eq!(text.lines().count(), 1, "{text}");
    assert!(value.get("erased").is_none());
}

/// X-DELTA-SYNC8-3: a purge that stopped, one whose deletes the storage refused and one a cap cut short are NOT a success:
/// `ok: false` (the exit code of the command), and the sentence says the old versions are not all erased. One that ran
/// through is. The refusal after a damaged pass names the first files that could not be read, and the JSON lists them.
/// RED on the old output: `ok: true` and exit 0 for all three; no file named.
#[test]
fn x_delta_sync8_3_a_purge_that_stopped_or_failed_is_no_success_and_a_refusal_names_the_files()
{
    use azul_storage::{
        meta::{
            reclaim::{ReclaimMode, ReclaimReport},
            NotYet,
        },
        rotation::ReencryptState,
    };

    let state = ReencryptState::new(0);
    let report = |shape: &dyn Fn(&mut ReclaimReport)| {
        let mut report = ReclaimReport::none(ReclaimMode::Delete);
        shape(&mut report);
        reencrypt_output("d_1", true, &state, Some(Ok(report)))
    };
    let (value, text) = report(&|r| r.stopped = Some(NotYet::Lease));
    assert_eq!(
        value["ok"],
        json!(false),
        "a purge that stopped on the lease: {text}"
    );
    assert_eq!(value["erased"]["complete"], json!(false));
    assert!(
        text.contains("NOT all erased") && text.contains("it stopped"),
        "{text}"
    );
    let (value, text) = report(&|r| r.failed = 2);
    assert_eq!(
        value["ok"],
        json!(false),
        "deletes the storage refused: {text}"
    );
    assert!(text.contains("refused 2 deletes"), "{text}");
    let (value, text) = report(&|r| r.capped = true);
    assert_eq!(value["ok"], json!(false), "a cap: {text}");
    let (value, text) = report(&|_| {});
    assert_eq!(
        value["ok"],
        json!(true),
        "a purge that ran through is a success: {text}"
    );
    assert!(!text.contains("NOT all erased"), "{text}");

    // The refusal after a damaged pass names the files (the first few, and how many more).
    let mut damaged = ReencryptState::new(0);
    damaged.failed = 3;
    damaged.failed_paths = vec![String::from("docs/a.docx"), String::from("b.bin")];
    let refused = String::from("nothing was erased from drive d_1: 3 files could not be read");
    let (value, text) = reencrypt_output("d_1", true, &damaged, Some(Err(refused)));
    assert_eq!(value["ok"], json!(false));
    assert_eq!(value["erased"]["damaged"], json!(["docs/a.docx", "b.bin"]));
    assert!(
        text.contains("docs/a.docx, b.bin") && text.contains("and 1 more"),
        "{text}"
    );
}

/// A run of `azdrive cloud reencrypt` that writes down what it was asked and in what order.
struct Recording {
    log: std::cell::RefCell<Vec<String>>,
    /// Whether the pass ends (false: it was stopped).
    over: bool,
    /// How many files the pass could not read.
    damaged: u64,
}

impl Reencrypting for Recording {
    fn pass(&self, state: &mut azul_storage::rotation::ReencryptState) -> Result<bool> {
        self.log.borrow_mut().push(format!(
            "pass, confirmed: {}",
            state.purge_answered_at().is_some()
        ));
        state.failed = self.damaged;
        state.packs_done = self.over;
        Ok(self.over)
    }

    fn erase(
        &self,
        state: &azul_storage::rotation::ReencryptState,
    ) -> std::result::Result<azul_storage::meta::reclaim::ReclaimReport, String> {
        self.log.borrow_mut().push(String::from("erase"));
        match state.erase_licence() {
            Ok(_) => Ok(azul_storage::meta::reclaim::ReclaimReport::none(
                azul_storage::meta::reclaim::ReclaimMode::Delete,
            )),
            Err(why) => Err(format!("nothing was erased: {why}")),
        }
    }
}

/// X-DELTA-SYNC7-5: the ORDER of `azdrive cloud reencrypt`, entered through the function the command calls. The
/// confirmation is recorded before the pass when the user asked for the erase, and only then; the erase is
/// asked after the pass and only when the pass is over; a pass that left damaged files is answered by the
/// licence's refusal, which the command prints after its own line. RED on a command that erased before the
/// pass, or after a stopped one, or confirmed afterwards: the log differs.
#[test]
fn x_delta_sync7_5_reencrypt_records_the_confirmation_first_and_erases_only_after_a_finished_pass(
) {
    let run = |erase: bool, over: bool, damaged: u64| {
        let recording = Recording {
            log: std::cell::RefCell::new(Vec::new()),
            over,
            damaged,
        };
        let (state, done, erased) = reencrypt_sequence(&recording, erase, 1_000).unwrap();
        (recording.log.into_inner(), state, done, erased)
    };

    let (log, state, done, erased) = run(true, true, 0);
    assert_eq!(
        log,
        ["pass, confirmed: true", "erase"],
        "confirm, pass, erase"
    );
    assert!(done && matches!(erased, Some(Ok(_))));
    assert_eq!(state.purge_answered_at(), Some(1_000));

    // No words: no confirmation, no erase.
    let (log, state, _, erased) = run(false, true, 0);
    assert_eq!(log, ["pass, confirmed: false"]);
    assert!(erased.is_none() && state.purge_answered_at().is_none());

    // A pass that was stopped erases nothing.
    let (log, _, done, erased) = run(true, false, 0);
    assert_eq!(
        log,
        ["pass, confirmed: true"],
        "the erase was not asked of a stopped pass"
    );
    assert!(!done && erased.is_none());

    // A pass that left damaged files: the erase is asked, the licence refuses, and the sentence says so.
    let (log, state, _, erased) = run(true, true, 2);
    assert_eq!(log, ["pass, confirmed: true", "erase"]);
    let Some(Err(refused)) = erased.clone() else {
        panic!("the erase must be refused after damage: {erased:?}");
    };
    assert!(
        refused.starts_with("nothing was erased") && refused.contains("2 files"),
        "{refused}"
    );
    let (value, text) = reencrypt_output("d_1", true, &state, Some(Err(refused)));
    assert_eq!(value["ok"], json!(false));
    assert!(
        text.lines()
            .next()
            .is_some_and(|l| l.contains("2 damaged ones left as they were")),
        "{text}"
    );
}

/// X-DELTA-KEYS2-4: `azdrive cloud rotate --yes --out F` locked the drive down and replaced its recovery
/// wrap, then wrote the code to F - and a path that could not be written ended the command with
/// the old code dead and the new one never seen. The file is made first, before the first call of
/// the token server or the bucket: a path that cannot be written is refused with nothing done, an
/// empty file made for a command that made no code goes again, and a file that was there stays as
/// it is.
#[test]
fn x_delta_keys2_4_an_unwritable_out_path_stops_the_command_before_its_first_call() {
    use azul_storage::testing::TempDir;
    let dir = TempDir::new("code-out");
    // Below a file: no folder can be made for it.
    let file = dir.path().join("a-file");
    std::fs::write(&file, "x").unwrap();
    assert!(
        prepare_code_file(Some(file.join("code.txt"))).is_err(),
        "refused at once"
    );
    assert!(
        prepare_code_file(None).unwrap().is_none(),
        "no path, no file"
    );

    let path = dir.path().join("code.txt");
    let made = prepare_code_file(Some(path.clone()))
        .unwrap()
        .expect("a file");
    assert_eq!(std::fs::metadata(&path).unwrap().len(), 0, "empty");
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mode = std::fs::metadata(&path).unwrap().permissions().mode();
        assert_eq!(mode & 0o077, 0, "this user's only: {mode:o}");
    }
    drop(made);
    assert!(
        !path.exists(),
        "the command made no code: the file goes again"
    );

    std::fs::write(&path, "older").unwrap();
    drop(prepare_code_file(Some(path.clone())).unwrap());
    assert_eq!(
        std::fs::read_to_string(&path).unwrap(),
        "older",
        "what was there stays"
    );
}

/// X-DELTA-KEYS2-4: the code made after the wrap is shown even when its file cannot be written
/// any more: in the JSON and the text, with the file's error as the warning beside it - the code
/// exists nowhere else.
#[test]
fn x_delta_keys2_4_a_code_that_cannot_be_written_to_its_file_is_shown_instead() {
    use azul_storage::{crypto::keys::RecoveryCode, testing::TempDir};
    let dir = TempDir::new("code-shown");
    let path = dir.path().join("code.txt");
    let file = prepare_code_file(Some(path.clone()))
        .unwrap()
        .expect("a file");
    // The file is not writable by the time the code is there: a folder stands in its place.
    std::fs::remove_file(&path).unwrap();
    std::fs::create_dir(&path).unwrap();
    let code = RecoveryCode::generate().unwrap();
    let (mut value, mut text) = (json!({"ok": true}), String::new());
    give_recovery_code(&code, Some(&file), &mut value, &mut text);
    assert_eq!(value["recovery_code"], json!(code.to_text().as_str()));
    assert!(value["recovery_code_file_error"].is_string(), "{value}");
    assert!(value.get("recovery_code_file").is_none(), "{value}");
    assert!(
        text.contains("warning: the recovery code could not be written"),
        "{text}"
    );
    assert!(
        text.contains(code.to_text().as_str()),
        "the code is on the screen: {text}"
    );

    // The file that takes it: the code is in it and not on the screen.
    let good = dir.path().join("good.txt");
    let file = prepare_code_file(Some(good.clone()))
        .unwrap()
        .expect("a file");
    let (mut value, mut text) = (json!({"ok": true}), String::new());
    give_recovery_code(&code, Some(&file), &mut value, &mut text);
    assert_eq!(
        std::fs::read_to_string(&good).unwrap(),
        format!("{}\n", code.to_text().as_str())
    );
    assert_eq!(
        value["recovery_code_file"],
        json!(good.display().to_string())
    );
    assert!(value.get("recovery_code").is_none() && !text.contains(code.to_text().as_str()));
    drop(file);
    assert!(good.exists(), "a file with the code in it stays");
}

/// After a key change the mail server still seals to the key before. `rotate` said so for the key of an older format only, so
/// whoever has a mail server of their own was told nothing, and it went on with the key that the change was made to replace.
#[test]
fn a_key_change_names_the_new_key_for_the_mail_server_and_says_when_it_cannot_be_read() {
    let record = DropPublicRecord { suite: 5, key_id: "0123456789abcdef0123456789abcdef".into(), public: "cHVibGlj".into() };
    let said = |record| {
        let (mut value, mut text) = (json!({"ok": true}), String::new());
        say_new_mail_key("d_1", record, &mut value, &mut text);
        (value, text)
    };

    let (value, text) = said(Ok(Some(record.clone())));
    let file = value["drop_file"].as_str().expect("the line for AzWorkspace");
    assert!(text.contains(file), "{text}");
    let line: Value = serde_json::from_str(file).unwrap();
    assert_eq!(line["drive"], "d_1");
    assert_eq!(serde_json::from_value::<DropPublicRecord>(line["drop"].clone()).unwrap(), record);

    let (value, text) = said(Ok(None));
    assert_eq!((value, text.as_str()), (json!({"ok": true}), ""), "a drive without incoming mail");

    let (value, text) = said(Err(azcloud_kit::error::CloudError::Failed("the bucket does not answer".into())));
    assert_eq!(value["ok"], json!(true), "the key change itself is done");
    assert!(value["drop_file_error"].as_str().unwrap().contains("the bucket does not answer"), "{value}");
    assert!(text.contains("azdrive cloud mail-key"), "it says how to get the key: {text}");
}

/// The words of the mail Worker are gone from the help, and the command that took its place is in it.
#[test]
fn the_help_names_the_command_for_the_key_of_the_mail_server() {
    assert!(USAGE.contains("\n  mail-key "));
    assert!(!USAGE.contains("mail-drop") && !USAGE.contains("Worker"), "{USAGE}");
}
