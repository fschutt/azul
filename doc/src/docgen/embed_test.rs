// Tests of embed.rs. This file is the body of the module `embed_test`.

use super::*;

const ID: &str = "aqz-KE-bpKQ";

fn yt(id: &str) -> Video {
    Video::YouTube { id: id.to_string(), list: None, start: None }
}

fn only(markdown: &str) -> (String, Embed) {
    let (text, mut embeds) = extract(markdown).expect("the post builds");
    assert_eq!(embeds.len(), 1, "one video in {markdown:?}, text {text:?}");
    (text, embeds.remove(0))
}

// ---- the links ----------------------------------------------------------------------------

#[test]
fn youtube_links_name_a_video() {
    let same = [
        format!("https://www.youtube.com/watch?v={ID}"),
        format!("http://youtube.com/watch?v={ID}"),
        format!("https://m.youtube.com/watch?v={ID}&feature=share"),
        format!("https://youtu.be/{ID}"),
        format!("https://youtu.be/{ID}?si=abcdef"),
        format!("https://www.youtube.com/embed/{ID}"),
        format!("https://www.youtube-nocookie.com/embed/{ID}?rel=0"),
        format!("//www.youtube.com/embed/{ID}"),
        format!("https://www.youtube.com/shorts/{ID}"),
        format!("https://www.youtube.com/live/{ID}"),
        format!("https://WWW.YouTube.com/watch?v={ID}"),
    ];
    for url in same {
        assert_eq!(parse_video_url(&url), Some(yt(ID)), "{url}");
    }
}

#[test]
fn the_start_time_and_the_list_are_kept() {
    let with = |url: &str| parse_video_url(url).expect(url);
    assert_eq!(
        with(&format!("https://www.youtube.com/watch?v={ID}&t=1m30s")),
        Video::YouTube { id: ID.into(), list: None, start: Some(90) }
    );
    assert_eq!(
        with(&format!("https://youtu.be/{ID}?t=90")),
        Video::YouTube { id: ID.into(), list: None, start: Some(90) }
    );
    assert_eq!(
        with(&format!("https://www.youtube.com/embed/{ID}?start=7&list=PLabcdefghijk")),
        Video::YouTube { id: ID.into(), list: Some("PLabcdefghijk".into()), start: Some(7) }
    );
    assert_eq!(
        with("https://www.youtube.com/playlist?list=PLabcdefghijk"),
        Video::YouTubeList { list: "PLabcdefghijk".into() }
    );
    assert_eq!(
        with("https://www.youtube.com/embed/videoseries?list=PLabcdefghijk"),
        Video::YouTubeList { list: "PLabcdefghijk".into() }
    );
    assert_eq!(
        with("https://www.youtube.com/watch?list=PLabcdefghijk"),
        Video::YouTubeList { list: "PLabcdefghijk".into() }
    );
}

#[test]
fn times_are_read_in_every_form_and_bounded() {
    assert_eq!(parse_time("90"), Some(90));
    assert_eq!(parse_time("90s"), Some(90));
    assert_eq!(parse_time("1m30s"), Some(90));
    assert_eq!(parse_time("1h2m3s"), Some(3723));
    assert_eq!(parse_time("2m"), Some(120));
    for bad in ["", "s", "m1", "1x", "-5", "1.5", "99999999999", "1h1h99999999999s", "360000"] {
        assert_eq!(parse_time(bad), None, "{bad:?}");
    }
}

#[test]
fn vimeo_links_name_a_video() {
    let vimeo = |id: &str, hash: Option<&str>, start| Video::Vimeo {
        id: id.into(),
        hash: hash.map(str::to_string),
        start,
    };
    assert_eq!(parse_video_url("https://vimeo.com/76979871"), Some(vimeo("76979871", None, None)));
    assert_eq!(
        parse_video_url("https://vimeo.com/76979871/abcdef1234"),
        Some(vimeo("76979871", Some("abcdef1234"), None))
    );
    assert_eq!(
        parse_video_url("https://player.vimeo.com/video/76979871?h=abcdef1234#t=30s"),
        Some(vimeo("76979871", Some("abcdef1234"), Some(30)))
    );
}

#[test]
fn other_addresses_are_not_videos() {
    let not = [
        "https://example.com/watch?v=aqz-KE-bpKQ",
        "https://youtube.com.evil.example/watch?v=aqz-KE-bpKQ",
        "https://evilyoutube.com/watch?v=aqz-KE-bpKQ",
        "https://youtube.com@evil.example/watch?v=aqz-KE-bpKQ",
        "https://www.youtube.com:8443/watch?v=aqz-KE-bpKQ",
        "https://www.youtube.com/watch?v=short",
        "https://www.youtube.com/watch?v=aqz-KE-bpKQextra",
        "https://www.youtube.com/watch?v=aqz-KE-bpK\"",
        "https://www.youtube.com/watch?v=<script>x",
        "https://www.youtube.com/results?search_query=x",
        "https://www.youtube.com/channel/UCabcdefghijklmnopqrstuv",
        "https://youtu.be/",
        "https://youtu.be/aqz-KE-bpKQ/more",
        "https://vimeo.com/channels/staffpicks",
        "https://vimeo.com/abc",
        "https://vimeo.com/76979871/zz",
        "https://player.vimeo.com/76979871",
        "javascript:alert(1)",
        "data:text/html,x",
        "ftp://youtu.be/aqz-KE-bpKQ",
        "youtu.be/aqz-KE-bpKQ",
        "",
    ];
    for url in not {
        assert_eq!(parse_video_url(url), None, "{url}");
    }
}

#[test]
fn the_frame_and_the_watch_address() {
    let video = Video::YouTube { id: ID.into(), list: Some("PLabcdefghijk".into()), start: Some(90) };
    assert_eq!(
        video.frame_url(),
        format!("https://www.youtube-nocookie.com/embed/{ID}?start=90&list=PLabcdefghijk")
    );
    assert_eq!(video.watch_url(), format!("https://www.youtube.com/watch?v={ID}&list=PLabcdefghijk&t=90s"));
    assert_eq!(yt(ID).frame_url(), format!("https://www.youtube-nocookie.com/embed/{ID}"));
    assert_eq!(
        Video::YouTubeList { list: "PLabcdefghijk".into() }.frame_url(),
        "https://www.youtube-nocookie.com/embed/videoseries?list=PLabcdefghijk"
    );
    let vimeo = Video::Vimeo { id: "76979871".into(), hash: Some("abcdef1234".into()), start: Some(30) };
    assert_eq!(vimeo.frame_url(), "https://player.vimeo.com/video/76979871?dnt=1&h=abcdef1234#t=30s");
    assert_eq!(vimeo.watch_url(), "https://vimeo.com/76979871/abcdef1234");
}

// ---- the four ways to name a video --------------------------------------------------------

#[test]
fn a_link_on_a_line_of_its_own() {
    let (text, embed) = only(&format!("Before.\n\nhttps://www.youtube.com/watch?v={ID}\n\nAfter."));
    assert_eq!(embed.video, yt(ID));
    assert_eq!(embed.title, "YouTube video");
    assert!(text.contains("\nAZEMBED0Z\n"), "{text:?}");
    assert!(text.starts_with("Before.") && text.trim_end().ends_with("After."));
    assert!(!text.contains("youtube"));
}

#[test]
fn a_link_in_angle_brackets_or_after_spaces() {
    assert_eq!(only(&format!("<https://youtu.be/{ID}>")).1.video, yt(ID));
    assert_eq!(only(&format!("   https://youtu.be/{ID}   ")).1.video, yt(ID));
}

#[test]
fn a_link_inside_a_sentence_stays_a_link() {
    let markdown = format!("Watch https://youtu.be/{ID} later.");
    let (text, embeds) = extract(&markdown).unwrap();
    assert!(embeds.is_empty());
    assert_eq!(text, markdown);
}

#[test]
fn a_link_to_another_site_stays_a_link() {
    let markdown = "https://example.com/video";
    assert_eq!(extract(markdown).unwrap(), (markdown.to_string(), vec![]));
}

#[test]
fn the_image_form_takes_its_title_from_the_alt_text() {
    let (text, embed) = only(&format!("![The **demo** of *Azul*](https://www.youtube.com/watch?v={ID})"));
    assert_eq!(embed.video, yt(ID));
    assert_eq!(embed.title, "The demo of Azul");
    assert!(text.contains("AZEMBED0Z"));
}

#[test]
fn the_image_form_with_a_title_and_a_short_link() {
    let (_, embed) = only(&format!("![Talk](https://youtu.be/{ID}?t=90 \"A title\")"));
    assert_eq!(embed.video, Video::YouTube { id: ID.into(), list: None, start: Some(90) });
    assert_eq!(embed.title, "Talk");
}

#[test]
fn the_image_form_without_alt_text_gets_a_default_title() {
    assert_eq!(only(&format!("![](https://youtu.be/{ID})")).1.title, "YouTube video");
}

#[test]
fn an_image_in_the_middle_of_a_line_splits_the_paragraph() {
    let (text, _) = only(&format!("Look: ![v](https://youtu.be/{ID}) and more text."));
    let lines: Vec<&str> = text.lines().collect();
    assert_eq!(lines, ["Look:", "", "AZEMBED0Z", "", "and more text."]);
}

#[test]
fn an_ordinary_image_stays() {
    let markdown = "![logo](/ui/images/logo.png)\n\n![x](https://example.com/a.png)";
    assert_eq!(extract(markdown).unwrap(), (markdown.to_string(), vec![]));
}

const DIALOG: &str = "<iframe width=\"560\" height=\"315\" src=\"https://www.youtube.com/embed/aqz-KE-bpKQ?si=abcdEFGH12345678\" \
    title=\"YouTube video player\" frameborder=\"0\" allow=\"accelerometer; autoplay; clipboard-write; encrypted-media; \
    gyroscope; picture-in-picture; web-share\" referrerpolicy=\"strict-origin-when-cross-origin\" allowfullscreen></iframe>";

#[test]
fn the_iframe_of_the_embed_dialog() {
    let (text, embed) = only(&format!("Intro.\n\n{DIALOG}\n\nOutro."));
    assert_eq!(embed.video, yt(ID));
    assert_eq!(embed.title, "YouTube video player");
    assert!(!text.to_lowercase().contains("iframe"));
}

#[test]
fn an_iframe_over_several_lines_and_with_other_quotes() {
    let markdown = format!(
        "<IFrame\n  width=560\n  src='https://www.youtube-nocookie.com/embed/{ID}'\n  title = 'A &amp; B'\n  allowfullscreen\n>\n</IFrame>"
    );
    let (_, embed) = only(&markdown);
    assert_eq!(embed.video, yt(ID));
    assert_eq!(embed.title, "A & B");
}

#[test]
fn a_vimeo_iframe() {
    let (_, embed) = only(
        "<iframe src=\"https://player.vimeo.com/video/76979871?h=abcdef1234&amp;title=0\" width=\"640\"></iframe>",
    );
    assert!(matches!(embed.video, Video::Vimeo { ref id, .. } if id == "76979871"));
    assert_eq!(embed.title, "Vimeo video");
}

#[test]
fn text_around_an_iframe_stays_as_paragraphs() {
    let (text, _) = only(&format!("Before {DIALOG} after."));
    let lines: Vec<&str> = text.lines().collect();
    assert_eq!(lines, ["Before", "", "AZEMBED0Z", "", "after."]);
}

#[test]
fn two_videos_on_one_line_keep_their_order() {
    let (text, embeds) = extract(&format!("{DIALOG}{DIALOG}")).unwrap();
    assert_eq!(embeds.len(), 2);
    assert!(text.contains("AZEMBED0Z") && text.contains("AZEMBED1Z"));
}

// ---- what must not become a video -----------------------------------------------------------

#[test]
fn an_iframe_of_another_host_stops_the_build() {
    for src in [
        "https://evil.example/embed/aqz-KE-bpKQ",
        "https://youtube.com.evil.example/embed/aqz-KE-bpKQ",
        "https://www.youtube.com@evil.example/embed/aqz-KE-bpKQ",
        "javascript:alert(1)",
        "data:text/html,<script>alert(1)</script>",
        "https://youtu.be/aqz-KE-bpKQ",
        "https://vimeo.com/76979871",
        "/relative/path",
        "",
    ] {
        let error = extract(&format!("Text.\n<iframe src=\"{src}\"></iframe>")).unwrap_err();
        assert!(error.starts_with("line 2: "), "{error}");
    }
}

#[test]
fn an_iframe_of_an_allowed_host_that_is_not_a_video_stops_the_build() {
    let error = extract("<iframe src=\"https://www.youtube.com/results?search_query=x\"></iframe>").unwrap_err();
    assert!(error.contains("not a video"), "{error}");
}

#[test]
fn a_broken_iframe_stops_the_build() {
    assert!(extract("<iframe src=\"https://www.youtube.com/embed/aqz-KE-bpKQ\"").unwrap_err().contains("not closed"));
    assert!(extract("<iframe width=\"5\"></iframe>").unwrap_err().contains("no src"));
    assert!(extract(&format!("a\nb\n<iframe\n{}", "x\n".repeat(40))).unwrap_err().contains("line 3"));
}

#[test]
fn code_is_left_alone() {
    let markdown = format!(
        "```html\n{DIALOG}\n```\n\n~~~\nhttps://youtu.be/{ID}\n~~~\n\n    {DIALOG}\n\nUse `<iframe>` for it and `![x](https://youtu.be/{ID})` too."
    );
    let (text, embeds) = extract(&markdown).unwrap();
    assert!(embeds.is_empty());
    assert_eq!(text, markdown);
}

#[test]
fn a_fence_that_never_closes_hides_the_rest() {
    let markdown = format!("```\n{DIALOG}");
    assert!(extract(&markdown).unwrap().1.is_empty());
}

// ---- the frame of a video ----------------------------------------------------------------------

/// The permissions of the frame: those of the embed code of YouTube, without sharing.
const ALLOW: &str = "allow=\"accelerometer; autoplay; clipboard-write; encrypted-media; gyroscope; picture-in-picture\"";

#[test]
fn a_youtube_video_is_the_frame_of_the_player_that_shows_the_picture_of_youtube() {
    let html = render(&Embed { video: yt(ID), title: "The demo".into() });
    for part in [
        "<figure class=\"fl-embed\" data-pagefind-ignore>",
        "<div class=\"fl-embed-frame\"><iframe ",
        &format!("src=\"https://www.youtube-nocookie.com/embed/{ID}\""),
        "title=\"The demo\"",
        "loading=\"lazy\"",
        " allowfullscreen ",
        "referrerpolicy=\"strict-origin-when-cross-origin\"",
        ALLOW,
        &format!("<p class=\"fl-embed-print\"><a href=\"https://www.youtube.com/watch?v={ID}\">The demo</a></p>"),
    ] {
        assert!(html.contains(part), "missing {part:?} in {html}");
    }
    assert_eq!(html.matches("<iframe").count(), 1);
    // no box of our own over the player: no button, no note, no script, no data for a script
    for gone in ["<button", "<script", "<noscript", "fl-embed-facade", "fl-embed-play", "data-id=", "Plays on YouTube"] {
        assert!(!html.contains(gone), "{gone} in {html}");
    }
}

#[test]
fn the_start_time_and_the_list_are_in_the_address_of_the_frame() {
    let html = render(&Embed { video: Video::YouTube { id: ID.into(), list: Some("PLabcdefghijk".into()), start: Some(90) }, title: "T".into() });
    assert!(html.contains(&format!("src=\"https://www.youtube-nocookie.com/embed/{ID}?start=90&amp;list=PLabcdefghijk\"")), "{html}");
    assert!(html.contains(&format!("href=\"https://www.youtube.com/watch?v={ID}&amp;list=PLabcdefghijk&amp;t=90s\"")), "{html}");
}

#[test]
fn a_playlist_is_the_frame_of_the_list() {
    let html = render(&Embed { video: Video::YouTubeList { list: "PLabcdefghijk".into() }, title: "Playlist".into() });
    assert!(html.contains("src=\"https://www.youtube-nocookie.com/embed/videoseries?list=PLabcdefghijk\"") && html.contains("title=\"Playlist\""), "{html}");
    assert_eq!(html.matches("<iframe").count(), 1);
}

#[test]
fn a_vimeo_video_has_the_same_frame() {
    let video = Video::Vimeo { id: "76979871".into(), hash: None, start: None };
    let html = render(&Embed { video, title: "The demo".into() });
    for part in [
        "<figure class=\"fl-embed\" data-pagefind-ignore>",
        "<div class=\"fl-embed-frame\">",
        "src=\"https://player.vimeo.com/video/76979871?dnt=1\"",
        "title=\"The demo\"",
        "loading=\"lazy\"",
        " allowfullscreen ",
        "referrerpolicy=\"strict-origin-when-cross-origin\"",
        ALLOW,
        "sandbox=\"allow-scripts allow-same-origin",
        "<p class=\"fl-embed-print\"><a href=\"https://vimeo.com/76979871\">The demo</a></p>",
    ] {
        assert!(html.contains(part), "missing {part:?} in {html}");
    }
    assert_eq!(html.matches("<iframe").count(), 1);
}

#[test]
fn a_title_cannot_leave_its_attribute() {
    for video in [yt(ID), Video::Vimeo { id: "123".into(), hash: None, start: None }] {
        let html = render(&Embed { video, title: "\"><script>alert(1)</script>".into() });
        assert!(!html.contains("<script"), "{html}");
        assert!(html.contains("title=\"&quot;&gt;&lt;script&gt;alert(1)&lt;/script&gt;\""));
    }
}

// ---- the rules ----------------------------------------------------------------------------------

const STYLES: &str = include_str!("../../templates/embed.css");

#[test]
fn the_frame_is_16_to_9_and_as_wide_as_the_text_and_the_site_has_no_script_for_it() {
    let styles = STYLES.split_whitespace().collect::<Vec<_>>().join(" ");
    assert!(styles.contains(".fl-embed-frame { position: relative; width: 100%; aspect-ratio: 16 / 9;"), "the box is 16:9 and as wide as the text");
    assert!(styles.contains(".fl-embed-frame iframe { position: absolute; inset: 0; width: 100%; height: 100%; border: 0; }"), "the frame fills the box");
    for gone in [".fl-embed-play", ".fl-embed-note", ".fl-embed-link", "scripting"] {
        assert!(!STYLES.contains(gone), "{gone} is left in embed.css");
    }
    // the styles load nothing
    for forbidden in ["url(", "@import", "@font-face"] {
        assert!(!STYLES.contains(forbidden), "{forbidden}");
    }
    let templates = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("templates");
    assert!(!templates.join("embed.js").exists(), "the script of the facade is gone");
}

#[test]
fn the_markup_is_one_text_every_time_and_a_page_read_again_names_the_same_videos() {
    let embeds = vec![Embed { video: yt(ID), title: "One".into() }, Embed { video: Video::Vimeo { id: "123".into(), hash: None, start: None }, title: "Two".into() }];
    assert_eq!(render(&embeds[0]), render(&embeds[0].clone()));
    let page = insert("<p>Intro</p>\n<p>AZEMBED0Z</p>\n<p>AZEMBED1Z</p>", &embeds);
    assert_eq!(insert(&page, &embeds), page, "a second pass changes nothing");
    // the frame read as the text of a post is the same video with the same title
    let (_, again) = extract(&insert("<p>AZEMBED0Z</p>", &embeds[..1])).unwrap();
    assert_eq!(again, embeds[..1].to_vec());
}

#[test]
fn the_frames_replace_their_tokens() {
    let embeds = vec![
        Embed { video: yt(ID), title: "One".into() },
        Embed { video: yt("bbbbbbbbbbb"), title: "Two".into() },
    ];
    let page = insert("<p>Intro</p>\n<p>AZEMBED0Z</p>\n<ul><li>AZEMBED1Z</li></ul>", &embeds);
    assert_eq!(page.matches("<figure").count(), 2);
    assert!(!page.contains("AZEMBED") && !page.contains("<p><figure"));
    assert!(page.find("One").unwrap() < page.find("Two").unwrap());
}

#[test]
fn token_lines_are_recognized() {
    assert!(is_token_line("AZEMBED0Z") && is_token_line("  AZEMBED12Z "));
    assert!(!is_token_line("AZEMBEDZ") && !is_token_line("AZEMBED1") && !is_token_line("text AZEMBED1Z"));
}
