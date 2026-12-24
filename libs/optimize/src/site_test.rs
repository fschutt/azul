use azul_storage::testing::TempDir;

use super::*;

#[test]
fn the_names_of_pictures_are_found_in_pages_styles_and_scripts() {
    let mut names = HashSet::new();
    names_in(br#"<img src="/img/A-b.PNG" srcset='x/c.jpeg 2x,d.webp?v=2'> url(e.jpg)} "\u002ff.png" .png .pngx g.gif a.map"#, &mut names);
    let mut names: Vec<String> = names.into_iter().collect();
    names.sort_unstable();
    assert_eq!(names, [".png", "a-b.png", "c.jpeg", "d.webp", "e.jpg", "u002ff.png"]);
}

#[test]
fn a_picture_loses_pixels_only_when_a_page_shows_it_and_no_script_names_it() {
    let dir = TempDir::new("smaller");
    let files: Vec<Walked> = [("/index.html", "<img src=shown.png><img src=both.png>"), ("/app.js", "load('both.png'); load('script.png')"), ("/game.html", "<img src=read.png><script>c.getImageData(0,0,1,1)</script>")]
        .iter()
        .map(|(path, text)| {
            let disk = dir.path().join(&path[1..]);
            fs::write(&disk, text).unwrap();
            Walked { path: (*path).to_string(), disk, len: text.len() as u64 }
        })
        .collect();
    let named = Named::of(&files).unwrap();
    assert!(named.only_shown("/img/Shown.png"));
    for path in ["/both.png", "/script.png", "/read.png", "/nobody.png"] {
        assert!(!named.only_shown(path), "{path}");
    }
}

#[test]
fn forms_are_kept_by_content_and_made_again_when_a_file_is_not_whole() {
    let dir = TempDir::new("smaller");
    let forms = Ok(Forms { avif: Form::Made(vec![1; 30]), webp: Form::NotTried(NotTried::HasLoss) });
    keep(dir.path(), "a-1l", &forms).unwrap();
    assert_eq!(kept(dir.path(), "a-1l").unwrap(), Some(forms));
    let none = Ok(Forms { avif: Form::LooksDifferent, webp: Form::NotSmaller });
    keep(dir.path(), "b-1", &none).unwrap();
    assert_eq!(kept(dir.path(), "b-1").unwrap(), Some(none), "that a picture has no smaller form is kept, too");
    keep(dir.path(), "d-1", &Err(Left::Moves)).unwrap();
    assert_eq!(kept(dir.path(), "d-1").unwrap(), Some(Err(Left::Moves)));
    assert_eq!(kept(dir.path(), "c-1").unwrap(), None);
    fs::write(dir.path().join("e-1.seen"), "made:3 a-word-of-later").unwrap();
    assert_eq!(kept(dir.path(), "e-1").unwrap(), None, "a word that nobody knows is no answer");
    fs::remove_file(dir.path().join("e-1.seen")).unwrap();
    fs::write(dir.path().join("a-1l.avif"), [1; 29]).unwrap();
    assert_eq!(kept(dir.path(), "a-1l").unwrap(), None);
    fs::File::options().write(true).open(dir.path().join("a-1l.seen")).unwrap().set_modified(SystemTime::UNIX_EPOCH).unwrap();
    trim(dir.path(), 60).unwrap();
    assert!(!dir.path().join("a-1l.avif").exists() && dir.path().join("b-1.seen").exists());
}

#[test]
fn work_side_by_side_comes_back_in_order() {
    let items: Vec<usize> = (0..100).collect();
    assert_eq!(side_by_side(&items, 7, |n| n * 2), items.iter().map(|n| n * 2).collect::<Vec<_>>());
    assert!(side_by_side(&[] as &[usize], 4, |n| *n).is_empty());
}

fn walked(dir: &TempDir, files: &[(&str, &str)]) -> Vec<Walked> {
    files
        .iter()
        .map(|(path, text)| {
            let disk = dir.path().join(path[1..].replace('/', "-"));
            fs::write(&disk, text).unwrap();
            Walked { path: (*path).to_string(), disk, len: text.len() as u64 }
        })
        .collect()
}

#[test]
fn a_text_that_somebody_looks_at_stays_as_it_is() {
    let dir = TempDir::new("smaller");
    let page = "<link rel=stylesheet href='/run.css'><script src=run.js></script><script src=sum.js integrity='sha384-x'></script><a class=x href=/open.js>open</a><img src=run.svg>";
    let wide = "a   =   1\n";
    let files = walked(
        &dir,
        &[
            ("/index.html", page),
            ("/run.css", "a  {  }"),
            ("/run.js", "fetch('/read.svg')   "),
            ("/run.svg", "<svg>  <g/>  </svg>"),
            ("/read.svg", "<svg>  <g/>  </svg>"),
            ("/sum.js", wide),
            ("/open.js", wide),
            ("/app.3f9a1c2b7d.js", wide),
            ("/mapped.js", wide),
            ("/mapped.js.map", "{}"),
            ("/wp-includes/js/a.js", wide),
        ],
    );
    let mut out = Optimized::default();
    texts(&files, &Named::of(&files).unwrap(), &mut out).unwrap();
    let mut paths: Vec<&str> = out.changed.iter().map(|(path, _)| path.as_str()).collect();
    paths.sort_unstable();
    assert_eq!(paths, ["/run.css", "/run.js", "/run.svg"]);
    assert_eq!(out.fates.count(Step::Texts, Fate::Smaller), 3);
    for why in [Why::ReadByScript, Why::Integrity, Why::Opened, Why::HashedName, Why::SourceMap, Why::WordPress] {
        assert_eq!(out.fates.count(Step::Texts, Fate::Left(why)), 1, "{why:?}");
    }
    assert_eq!(out.fates.all(Step::Texts), 9, "each style, script and SVG picture has one fate");
}

#[test]
fn a_page_that_says_a_hash_apart_from_its_tag_keeps_the_files_it_names() {
    let dir = TempDir::new("smaller");
    let map = r#"<script type="importmap">{"integrity":{"/app.js":"sha384-x"}}</script>"#;
    let files = walked(&dir, &[("/index.html", map), ("/app.js", "let a  =  1;\n\n\n// a word\n"), ("/other.css", "a  {  }")]);
    let mut out = Optimized::default();
    texts(&files, &Named::of(&files).unwrap(), &mut out).unwrap();
    assert_eq!((out.fates.of_file("/app.js").as_str(), out.changed.len()), ("styles, scripts, SVG: hash in a page", 1));
}

#[test]
fn a_hash_counts_for_the_page_unless_it_stands_in_the_tag_of_its_file() {
    let tag = "<link href=https://cdn.test/grid.min.css integrity='sha384-x'>";
    for own in ["", "<SCRIPT defer integrity=\"sha384-x sha384-y\" src = '/js/a@v1.min.js?v=2#x'></script>", "<link rel=modulepreload crossorigin href=\"b.mjs\" integrity=sha384-x>"] {
        assert!(!says_hash_apart(format!("{tag}{own}").as_bytes()), "{own}");
    }
    for apart in [
        "<script type=importmap>{'integrity':{'/a.js':'sha384-x'}}</script>",
        "<script integrity='sha384-x' src=/run></script>",
        "<script>s.integrity = 'sha384-x'</script>",
        // A "less than", and the tag ends at the end of the script.
        "<script>for(var i=1;i<3;i++){s.src='/js/'+i+'.js';s.integrity=['','sha384-x','sha384-y'][i];add(s)}</script>",
        "<script>add('<script src=\"/js/'+v+'.js\" integrity=\"'+(v=='a'?'sha384-x':'sha384-y')+'\">')</script>",
        // The `>` of the function ends what is looked at.
        "<script integrity='sha384-x' onerror=\"load('/b.js').then(()=>1)\" src='/a.js'></script>",
        "<script src='/app%40v1.js' integrity='sha384-x'></script>",
        "<script src='{{asset}}.js' integrity='sha384-x'></script>",
        "<img src='/a.js' integrity='sha384-x'>",
    ] {
        assert!(says_hash_apart(format!("{tag}{apart}").as_bytes()), "{apart}");
    }
}

#[test]
fn pictures_wait_for_each_other_when_they_are_large() {
    let (at_once, now, most) = (AtOnce::new(), AtomicUsize::new(0), AtomicUsize::new(0));
    std::thread::scope(|scope| {
        for pixels in [PIXELS_AT_ONCE * 9, PIXELS_AT_ONCE / 2, PIXELS_AT_ONCE / 2, PIXELS_AT_ONCE / 2, usize::MAX] {
            let (at_once, now, most) = (&at_once, &now, &most);
            scope.spawn(move || {
                at_once.with(pixels, || {
                    let part = pixels.min(PIXELS_AT_ONCE);
                    most.fetch_max(now.fetch_add(part, Ordering::SeqCst) + part, Ordering::SeqCst);
                    std::thread::sleep(Duration::from_millis(5));
                    now.fetch_sub(part, Ordering::SeqCst);
                });
            });
        }
    });
    assert_eq!((most.into_inner(), now.into_inner()), (PIXELS_AT_ONCE, 0));
}

#[test]
fn a_kept_form_whose_bytes_are_others_is_made_again() {
    let dir = TempDir::new("smaller");
    let forms = Ok(Forms { avif: Form::Made(b"the form".to_vec()), webp: Form::NotSmaller });
    keep(dir.path(), "x", &forms).unwrap();
    assert_eq!(kept(dir.path(), "x").unwrap(), Some(forms));
    fs::write(dir.path().join("x.avif"), "THE FORM").unwrap();
    assert_eq!(kept(dir.path(), "x").unwrap(), None);
}

#[test]
fn a_script_that_knows_hashes_keeps_the_texts_around_it() {
    for (path, folder) in [
        ("/load.js", "/"),
        ("/assets/load.js", "/"),
        ("/static/js/load.js", "/static/"),
        ("/wp-content/plugins/a/load.js", "/wp-content/plugins/a/"),
        ("/wp-content/plugins/a/js/dist/load.js", "/wp-content/plugins/a/"),
        ("/shop/wp-content/themes/b/js/load.js", "/shop/wp-content/themes/b/"),
        ("/wp-content/plugins/load.js", "/wp-content/"),
    ] {
        assert_eq!(around(path), folder, "{path}");
    }
    let dir = TempDir::new("smaller-around");
    let all = [
        ("/wp-content/plugins/a/load.js", "tag.integrity = 'sha384-x'; load('/far/named.css')"),
        ("/wp-content/plugins/a/css/a.css", "a  {  }"),
        ("/wp-content/plugins/b/b.css", "a  {  }"),
        ("/far/named.css", "a  {  }"),
        ("/wp-content/themes/c/package-lock.json", "{ \"integrity\": \"sha512-x\" }"),
        ("/wp-content/themes/c/c.css", "a  {  }"),
    ];
    let files = walked(&dir, &all);
    let mut out = Optimized::default();
    texts(&files, &Named::of(&files).unwrap(), &mut out).unwrap();
    let changed: Vec<&str> = out.changed.iter().map(|(path, _)| path.as_str()).collect();
    assert_eq!(changed, ["/wp-content/plugins/b/b.css", "/wp-content/themes/c/c.css"], "the lock file of npm speaks of packages");
    assert_eq!(out.fates.count(Step::Texts, Fate::Left(Why::Integrity)), 3);
}

#[test]
fn php_that_knows_hashes_by_handle_keeps_its_theme() {
    let dir = TempDir::new("smaller-handle");
    let hash = "aB3/".repeat(16);
    let by_handle = format!("<?php $integrity = ['main' => 'sha384-{hash}'];");
    let by_name = format!("<?php style('https://cdn.test/grid.min.css', ['integrity' => 'sha384-{hash}']);");
    let all = [
        ("/wp-content/themes/a/inc/sri.php", by_handle.as_str()),
        ("/wp-content/themes/a/js/main.js", "let a  =  1;"),
        ("/wp-content/themes/b/functions.php", by_name.as_str()),
        ("/wp-content/themes/b/b.css", "a  {  }"),
        ("/wp-content/themes/c/pay.php", "<?php // integrity: WECHATPAY2-SHA256-RSA2048, 'sha256-' . $made"),
        ("/wp-content/themes/c/c.css", "a  {  }"),
        ("/inc/sri.php", by_handle.as_str()),
    ];
    let files = walked(&dir, &all);
    let mut out = Optimized::default();
    texts(&files, &Named::of(&files).unwrap(), &mut out).unwrap();
    let changed: Vec<&str> = out.changed.iter().map(|(path, _)| path.as_str()).collect();
    assert_eq!(changed, ["/wp-content/themes/b/b.css", "/wp-content/themes/c/c.css"], "the hash of b is of a file elsewhere and named beside it, and c has none");
}

#[test]
fn what_a_service_worker_compares_keeps_its_bytes_and_gets_no_forms() {
    let dir = TempDir::new("smaller-worker");
    let long = "x".repeat(5000);
    // A large TIFF: what it says cannot be read.
    let photo = format!("II+\0 {long}");
    let files = walked(&dir, &[("/ngsw.json", r#"{"hashTable":{"/assets/a.jpg":"0a","/assets/b.tif":"1b"}}"#), ("/assets/a.jpg", &long), ("/assets/b.tif", &photo), ("/assets/c.jpg", &long)]);
    let out = Smaller::new(None).optimize(&site(""), &files).unwrap();
    assert_eq!(out.fates.count(Step::Pictures, Fate::Left(Why::Integrity)), 2);
    assert_eq!(out.fates.count(Step::Pictures, Fate::NotUnderstood), 1, "the one that the list does not name is looked at");
    assert!(out.changed.is_empty() && out.files.is_empty());
    assert!(out.warnings.len() == 1 && out.warnings[0].contains("/assets/b.tif"), "{:?}", out.warnings);
}

#[test]
fn a_script_at_the_top_that_knows_hashes_keeps_every_text() {
    let dir = TempDir::new("smaller");
    let files = walked(&dir, &[("/load.js", "tag.integrity  =  'sha384-x'"), ("/a.css", "a  {  }")]);
    let mut out = Optimized::default();
    texts(&files, &Named::of(&files).unwrap(), &mut out).unwrap();
    assert!(out.changed.is_empty());
    assert_eq!(out.fates.count(Step::Texts, Fate::Left(Why::Integrity)), 2);
}

/// A site with these files, all steps on.
fn site(more: &str) -> SiteMeta {
    let text = format!("format = 2\n[site]\nname = \"T\"\nhosts = [\"a.test\"]\nkind = \"static\"\n{more}");
    azlin_sdt::sitemeta::parse(&text, &azlin_sdt::sitemeta::Options { mode: azlin_sdt::sitemeta::Mode::Author, program_version: "0.2.0".to_string() }, &azlin_sdt::limits::Limits::default()).unwrap()
}

#[test]
fn a_closed_picture_in_a_folder_that_a_prefix_reads_gets_no_second_address() {
    let dir = TempDir::new("smaller");
    let long = "x".repeat(5000);
    let files = walked(&dir, &[("/public/secret/d.png", &long), ("/public/b.png", &long)]);
    let mut meta = site("");
    meta.routes.statics.push(azlin_sdt::sitemeta::StaticRoute { prefix: "/".to_string(), from: azlin_sdt::sitemeta::Source::Folder("public".to_string()) });
    meta.routes.deny.push("/secret/*".to_string());
    let out = Smaller::new(None).optimize(&meta, &files).unwrap();
    assert_eq!(out.fates.count(Step::Pictures, Fate::Left(Why::Closed)), 1, "{}", out.fates.report());
}

#[test]
fn each_picture_has_one_fate_also_one_that_is_no_picture() {
    let dir = TempDir::new("smaller");
    let long = "x".repeat(5000);
    let files = walked(&dir, &[("/a.jpg", &long), ("/b.gif", &long), ("/c.png", "tiny"), ("/secret/d.png", &long), ("/index.html", "<img src=a.jpg>")]);
    // A static site has no routes to close; the rule is the one of the server.
    let mut meta = site("");
    meta.routes.deny.push("/secret/*".to_string());
    let out = Smaller::new(None).optimize(&meta, &files).unwrap();
    let count = |fate| out.fates.count(Step::Pictures, fate);
    assert_eq!((count(Fate::NotUnderstood), count(Fate::Left(Why::Kind)), count(Fate::Left(Why::TooSmall)), count(Fate::Left(Why::Closed))), (1, 1, 1, 1));
    assert_eq!(out.fates.all(Step::Pictures), 4);
    assert!(out.fates.report().contains("not understood or failed: /a.jpg"));
    assert!(out.files.is_empty() && out.unkept.is_empty());
}

#[test]
fn a_picture_waits_for_the_next_package_when_the_time_is_up_and_a_kept_one_does_not() {
    let (dir, home) = (TempDir::new("smaller"), TempDir::new("smaller-home"));
    let long = "x".repeat(5000);
    let files = walked(&dir, &[("/a.jpg", &long), ("/b.png", &long[..4000])]);
    let of = |files: &[Walked], time: Duration| Smaller::new(Some(home.path())).within(time).optimize(&site(""), files).unwrap().fates;
    assert_eq!(of(&files[..1], MAKE_TIME).count(Step::Pictures, Fate::NotUnderstood), 1, "looked at, and what came of it is kept");
    let late = of(&files, Duration::ZERO);
    assert_eq!((late.count(Step::Pictures, Fate::NotUnderstood), late.count(Step::Pictures, Fate::Left(Why::NoTime))), (1, 1));
}

#[test]
fn how_far_the_pictures_are_is_said_every_ten_seconds() {
    static SAID: std::sync::Mutex<Vec<(usize, usize)>> = std::sync::Mutex::new(Vec::new());
    let begun = Instant::now().checked_sub(Duration::from_secs(25)).expect("a computer that runs for 25 seconds");
    let progress = Progress { tell: Some(|done, all| SAID.lock().unwrap().push((done, all))), begun, all: 3, done: AtomicUsize::new(0), said: AtomicU64::new(0) };
    (0..3).for_each(|_| progress.one_more());
    assert_eq!(*SAID.lock().unwrap(), [(1, 3)], "once for these 25 seconds");
}

#[test]
fn a_store_that_cannot_be_used_is_said_and_does_not_stop_the_packager() {
    let dir = TempDir::new("smaller");
    let files = walked(&dir, &[("/a.jpg", &"x".repeat(5000))]);
    // A file stands where the folder of the store would be.
    fs::write(dir.path().join(KEPT_DIR), "x").unwrap();
    let out = Smaller::new(Some(dir.path())).optimize(&site(""), &files).unwrap();
    assert_eq!(out.fates.count(Step::Pictures, Fate::NotUnderstood), 1);
    assert!(!out.unkept.is_empty());
}
