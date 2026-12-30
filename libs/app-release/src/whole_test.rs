//! The whole way on a folder that plays the server: a release is signed with throwaway keys, installed, updated, taken back, and a forged one is
//! refused. Nothing here is a stand-in for the code but the network.

use std::path::{Path, PathBuf};

use azul_storage::{testing::TempDir, HttpCall, HttpReply, Transport};

use crate::{
    bundle::{check_age, Ask, Bundle},
    fetch::Fetcher,
    files,
    list::{Audience, Rollout},
    marks::{Marks, Place},
    package,
    refusal::{Refusal, Why},
    sign::{list_of, Asset, Plan},
    source::Source,
    swap::{self, Disk, Folders},
    testkit::{package as packed, release_key, root, statement, trust, Keys, DAY, NOW},
};

const APP: &str = "azwriter";

/// A web server that is a folder, and knows `Range`.
struct Web(PathBuf);

impl Transport for Web {
    fn send(&self, call: &HttpCall) -> Result<HttpReply, String> {
        let path = call
            .url
            .strip_prefix("https://azlin.example/")
            .ok_or("another host")?;
        let Ok(bytes) = std::fs::read(self.0.join(path)) else {
            return Ok(HttpReply {
                status: 404,
                ..HttpReply::default()
            });
        };
        let Some((_, range)) = call.headers.iter().find(|(k, _)| k == "Range") else {
            return Ok(HttpReply {
                status: 200,
                body: bytes,
                ..HttpReply::default()
            });
        };
        let (start, end) = range
            .strip_prefix("bytes=")
            .and_then(|r| r.split_once('-'))
            .ok_or("a range")?;
        let (start, end): (usize, usize) = (
            start.parse().map_err(|_| "start")?,
            end.parse::<usize>()
                .map_err(|_| "end")?
                .min(bytes.len() - 1),
        );
        let headers = vec![(
            "Content-Range".to_string(),
            format!("bytes {start}-{end}/{}", bytes.len()),
        )];
        Ok(HttpReply {
            status: 206,
            headers,
            body: bytes[start..=end].to_vec(),
        })
    }
}

/// Publishes `version` in `web`, signed by `key`. The program says its version.
fn publish(web: &Path, version: &str, issued: u64, key: &Keys) {
    let files = web.join("dl/docs");
    std::fs::create_dir_all(&files).unwrap();
    std::fs::create_dir_all(web.join("dl/updates")).unwrap();
    let column = match crate::platform().as_str() {
        "linux-x86_64" => "linux",
        "linux-aarch64" => "linux-arm64",
        "macos-aarch64" => "macos-arm64",
        "macos-x86_64" => "macos-intel",
        _ => "windows",
    };
    let program = format!("#!/bin/sh\necho AzWriter {version}\n");
    let name = format!("AzWriter-{version}.tar.gz");
    std::fs::write(
        files.join(&name),
        packed(&[
            ("AzWriter-program", 0o755, program.as_bytes()),
            ("share/words.txt", 0o644, version.as_bytes()),
        ]),
    )
    .unwrap();
    let plan = Plan {
        channel: "stable".into(),
        version: version.into(),
        tag: version.into(),
        issued,
        days: 400,
        rollout: Rollout::Everyone,
        safe_from: [].into(),
        notes: [(
            "*".to_string(),
            vec![("en".to_string(), format!("This is {version}."))],
        )]
        .into(),
        folders: [(APP.to_string(), "docs".to_string())].into(),
    };
    let asset = Asset {
        name,
        app: "AzWriter".into(),
        column: column.into(),
    };
    let list = list_of(&files, &[asset], &plan, None, &[]).unwrap();
    let bundle = Bundle::new(
        Vec::new(),
        root().signed(statement(1, &root(), &release_key()).text()),
        key.signed(list.text()),
    );
    std::fs::write(web.join("dl/updates/stable.json"), bundle.to_bytes()).unwrap();
}

/// What a client does: look for a newer version, fetch it, check everything again and install it.
fn update(web: &Path, home: &Path, installed: &str) -> Result<Option<String>, Refusal> {
    let (transport, state, at) = (
        Web(web.to_path_buf()),
        Place::new(
            &home.join(".updates"),
            &home.join("azwriter/state"),
            "stable",
        ),
        Folders::new(&home.join("install")),
    );
    let source = Source::new(
        "https://azlin.example/dl/updates/{channel}.json",
        "https://azlin.example/dl/{folder}/{name}",
    );
    let fetcher = Fetcher::new(&transport).without_pauses();
    let bundle = Bundle::from_bytes(&fetcher.list(&source.list_url(APP, "stable"))?)?;
    let marks = Marks::read(&state)?;
    let opened = bundle.open(&trust(), &marks, "stable", NOW)?;
    check_age(&opened, &marks, APP)?;
    let marks = opened.marks().raise(&state)?;
    let Some(offer) = opened.list.offer(
        APP,
        installed,
        &crate::platform(),
        Audience::Cohort(99),
        NOW,
    )?
    else {
        return Ok(None);
    };
    let file = offer.file_for(&crate::platform()).unwrap();
    let path = fetcher.file(
        file,
        &[source.file_url("stable", offer, &file.name)],
        &home.join("staging"),
    )?;

    let ask = Ask {
        app: APP,
        version: &offer.version,
        channel: "stable",
    };
    let (release, taken) = bundle.release(&trust(), &marks, &ask, NOW)?;
    taken.raise(&state)?;
    let file = release.file_for(&crate::platform()).unwrap();
    swap::put(&Disk, &at, &mut |into| {
        let entries = package::lay_out(&path, file, into)?;
        std::fs::write(into.join("files.sha384"), files::record(&entries))
            .map_err(|e| Refusal::disk(into, &e, Why::NotWritable))
    })?;
    std::fs::remove_file(&path).unwrap();
    Ok(Some(release.version))
}

fn runs(home: &Path) -> String {
    let program = home.join("install/current/AzWriter-program");
    #[cfg(unix)]
    {
        let out = std::process::Command::new(&program).output().unwrap();
        assert!(out.status.success(), "{} does not run", program.display());
        String::from_utf8(out.stdout).unwrap().trim().to_string()
    }
    #[cfg(not(unix))]
    std::fs::read_to_string(program)
        .unwrap()
        .lines()
        .last()
        .unwrap()
        .trim_start_matches("echo ")
        .to_string()
}

#[test]
fn install_update_revert_and_a_forged_release() {
    let dir = TempDir::new("whole");
    let (web, home) = (dir.path().join("web"), dir.path().join("home"));
    publish(&web, "1.0.0", NOW - 10 * DAY, &release_key());
    assert_eq!(update(&web, &home, "0"), Ok(Some("1.0.0".into())));
    assert_eq!(runs(&home), "AzWriter 1.0.0");
    assert_eq!(update(&web, &home, "1.0.0"), Ok(None));

    publish(&web, "1.1.0", NOW - 5 * DAY, &release_key());
    assert_eq!(update(&web, &home, "1.0.0"), Ok(Some("1.1.0".into())));
    assert_eq!(runs(&home), "AzWriter 1.1.0");

    // A forged newer one: the server is somebody else's, the key is not ours.
    publish(&web, "6.6.6", NOW - DAY, &Keys::new(66));
    assert_eq!(update(&web, &home, "1.1.0").unwrap_err().why, Why::Unsigned);
    // The real list with another program behind it.
    publish(&web, "1.2.0", NOW - DAY, &release_key());
    let program = web.join("dl/docs/AzWriter-1.2.0.tar.gz");
    std::fs::write(
        &program,
        packed(&[(
            "AzWriter-program",
            0o755,
            b"#!/bin/sh\necho AzWriter 6.6.6\n",
        )]),
    )
    .unwrap();
    assert!(matches!(
        update(&web, &home, "1.1.0").unwrap_err().why,
        Why::Damaged | Why::Offline
    ));
    assert_eq!(
        runs(&home),
        "AzWriter 1.1.0",
        "a refused update changes nothing"
    );
    // An old list served again: genuine, and too old.
    publish(&web, "1.0.0", NOW - 10 * DAY, &release_key());
    assert_eq!(update(&web, &home, "1.1.0").unwrap_err().why, Why::Older);

    // Back to the version before. It is checked against its record first.
    let at = Folders::new(&home.join("install"));
    let record = |folder: &Path| {
        files::read_record(&std::fs::read_to_string(folder.join("files.sha384")).unwrap()).unwrap()
    };
    files::check(&at.prev(), &record(&at.prev())).unwrap();
    swap::back(&Disk, &at).unwrap();
    assert_eq!(runs(&home), "AzWriter 1.0.0");
}
