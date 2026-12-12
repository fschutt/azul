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

// ---- the facade of a YouTube video ------------------------------------------------------------

/// The addresses of other sites in the text, with the text before each: the loaded ones (a `src`, a stylesheet) would show here.
fn addresses(html: &str) -> Vec<String> {
    let mut out = Vec::new();
    for (at, _) in html.match_indices("http") {
        if html[at..].starts_with("https://") || html[at..].starts_with("http://") {
            out.push(String::from_utf8_lossy(&html.as_bytes()[at.saturating_sub(10)..at]).into_owned());
        }
    }
    out
}

#[test]
fn a_youtube_video_is_a_facade_that_asks_nobody_when_the_page_loads() {
    let html = render(&Embed { video: yt(ID), title: "The demo".into() });
    assert!(!html.contains("<iframe") && !html.contains("<script") && !html.contains("<link") && !html.contains("<img"), "{html}");
    for attribute in [" src=", "srcset=", "poster=", "data-src=", "data-href=", "url(", "@import"] {
        assert!(!html.contains(attribute), "{attribute} would load something: {html}");
    }
    assert!(!html.contains("nocookie"), "the host of the frame is not in the page before the click: {html}");
    // the only addresses of YouTube are the two links that load nothing: the one inside <noscript> and the one of the printed page
    let found = addresses(&html);
    assert_eq!(found.len(), 2, "{found:?} in {html}");
    assert!(found.iter().all(|before| before.ends_with("href=\"")), "{found:?}");
    let noscript = &html[html.find("<noscript>").unwrap()..html.find("</noscript>").unwrap()];
    assert!(noscript.contains(&format!("<a class=\"fl-embed-link\" href=\"https://www.youtube.com/watch?v={ID}\"")), "{noscript}");
    assert!(html.contains(&format!("<p class=\"fl-embed-print\"><a href=\"https://www.youtube.com/watch?v={ID}\">The demo</a></p>")));
}

#[test]
fn the_facade_has_a_dark_16_to_9_box_with_the_title_and_a_real_play_button() {
    let html = render(&Embed { video: yt(ID), title: "The demo".into() });
    for part in [
        "<figure class=\"fl-embed fl-embed-facade\" data-pagefind-ignore data-provider=\"youtube\"",
        "<div class=\"fl-embed-frame\"><button type=\"button\" class=\"fl-embed-play\">",
        "<span class=\"fl-embed-title\">The demo</span>",
        "<svg class=\"fl-embed-icon\" viewBox=\"0 0 64 64\" aria-hidden=\"true\" focusable=\"false\">",
        "<span class=\"fl-embed-note\">Plays on YouTube. Nothing is loaded before you click.</span></button>",
        &format!(" data-id=\"{ID}\""),
        " data-title=\"The demo\"",
        " data-allow=\"autoplay; encrypted-media; picture-in-picture\"",
        " data-sandbox=\"allow-scripts allow-same-origin",
    ] {
        assert!(html.contains(part), "missing {part:?} in {html}");
    }
    assert_eq!(html.matches("<button").count(), 1);
    assert!(html.find("<button").unwrap() < html.find("</button>").unwrap() && html.find("</button>").unwrap() < html.find("<noscript>").unwrap());
    assert!(!html.contains("data-start") && !html.contains("data-list"), "{html}");
}

#[test]
fn the_start_time_and_the_list_are_data_of_the_facade() {
    let html = render(&Embed { video: Video::YouTube { id: ID.into(), list: Some("PLabcdefghijk".into()), start: Some(90) }, title: "T".into() });
    assert!(html.contains(" data-start=\"90\"") && html.contains(" data-list=\"PLabcdefghijk\"") && html.contains(&format!(" data-id=\"{ID}\"")), "{html}");
    assert!(html.contains(&format!("href=\"https://www.youtube.com/watch?v={ID}&amp;list=PLabcdefghijk&amp;t=90s\"")), "{html}");
}

#[test]
fn a_playlist_is_a_facade_with_a_list_and_no_id() {
    let html = render(&Embed { video: Video::YouTubeList { list: "PLabcdefghijk".into() }, title: "Playlist".into() });
    assert!(html.contains("fl-embed-facade") && html.contains(" data-list=\"PLabcdefghijk\"") && !html.contains(" data-id="), "{html}");
    assert!(!html.contains("<iframe") && !html.contains("nocookie"));
    assert!(needs_script(&[Embed { video: Video::YouTubeList { list: "PLabcdefghijk".into() }, title: "x".into() }]));
}

#[test]
fn a_vimeo_video_keeps_its_frame() {
    let video = Video::Vimeo { id: "76979871".into(), hash: None, start: None };
    let html = render(&Embed { video: video.clone(), title: "The demo".into() });
    for part in [
        "<figure class=\"fl-embed\" data-pagefind-ignore>",
        "<div class=\"fl-embed-frame\">",
        "src=\"https://player.vimeo.com/video/76979871?dnt=1\"",
        "title=\"The demo\"",
        "loading=\"lazy\"",
        " allowfullscreen ",
        "referrerpolicy=\"strict-origin-when-cross-origin\"",
        "allow=\"encrypted-media; picture-in-picture\"",
        "sandbox=\"allow-scripts allow-same-origin",
        "<p class=\"fl-embed-print\"><a href=\"https://vimeo.com/76979871\">The demo</a></p>",
    ] {
        assert!(html.contains(part), "missing {part:?} in {html}");
    }
    assert_eq!(html.matches("<iframe").count(), 1);
    assert!(!needs_script(&[Embed { video, title: "x".into() }]), "a page with a Vimeo frame needs no script");
}

#[test]
fn a_title_cannot_leave_its_attribute() {
    for video in [yt(ID), Video::Vimeo { id: "123".into(), hash: None, start: None }] {
        let html = render(&Embed { video, title: "\"><script>alert(1)</script>".into() });
        assert!(!html.contains("<script"), "{html}");
        assert!(html.contains("title=\"&quot;&gt;&lt;script&gt;alert(1)&lt;/script&gt;\""));
    }
}

// ---- the script ---------------------------------------------------------------------------------

const SCRIPT: &str = include_str!("../../templates/embed.js");
const STYLES: &str = include_str!("../../templates/embed.css");

#[test]
fn the_script_makes_the_frame_after_the_click_and_only_then() {
    // the host of the frame is the one of the address a Rust embed would write, and it is the host without cookies
    let nocookie = yt(ID).frame_url();
    let origin = nocookie.strip_suffix(ID).unwrap();
    assert_eq!(origin, "https://www.youtube-nocookie.com/embed/");
    assert!(SCRIPT.contains(&format!("var ORIGIN = '{origin}';")), "the script has another host");
    let code = crate::docgen::heading_scale_test::strip_comments(SCRIPT);
    assert_eq!(
        code.matches("youtube").count(),
        code.matches("youtube-nocookie").count() + code.matches("'youtube'").count(),
        "an address of YouTube that is not the host without cookies"
    );
    // the pieces of the address, as `Video::frame_url` writes them
    for piece in ["'start=' + ", "'list=' + ", "'autoplay=1'", "'videoseries'", "encodeURIComponent"] {
        assert!(SCRIPT.contains(piece), "{piece}");
    }
    // the frame has what the owner asked for
    for piece in [
        "iframe.title = box.getAttribute('data-title')",
        "setAttribute('loading', 'lazy')",
        "setAttribute('allow', box.getAttribute('data-allow')",
        "setAttribute('sandbox', box.getAttribute('data-sandbox')",
        "setAttribute('referrerpolicy', 'strict-origin-when-cross-origin')",
        "setAttribute('allowfullscreen', '')",
    ] {
        assert!(SCRIPT.contains(piece), "{piece}");
    }
    // nothing runs when the page loads: one listener, for the click, and no request of its own
    assert_eq!(SCRIPT.matches("addEventListener").count(), 1);
    assert!(SCRIPT.contains("addEventListener('click'"));
    for forbidden in ["DOMContentLoaded", "onload", "IntersectionObserver", "fetch(", "XMLHttpRequest", "sendBeacon", "new Image", "setTimeout", "setInterval"] {
        assert!(!SCRIPT.contains(forbidden), "{forbidden}");
    }
    // the frame is made in `open`, and only the listener calls it
    assert_eq!(SCRIPT.matches("open(box);").count(), 1);
    assert!(SCRIPT[SCRIPT.find("addEventListener('click'").unwrap()..].contains("open(box);"));
    assert!(SCRIPT.contains("createElement('iframe')") && SCRIPT.matches("createElement").count() == 1);
    assert_eq!(asset_tags(), "<script src=\"/embed.js\" defer></script>");
}

#[test]
fn the_rules_of_the_facade_fill_the_box_show_the_focus_and_hide_the_dead_button() {
    for rule in [".fl-embed-play {", ".fl-embed-play:focus-visible { outline:", "@media (scripting: none) {", ".fl-embed-title {", ".fl-embed-icon {"] {
        assert!(STYLES.contains(rule), "no rule {rule:?}");
    }
    let styles = STYLES.split_whitespace().collect::<Vec<_>>().join(" ");
    assert!(styles.contains("@media (scripting: none) { .fl-embed-play { display: none; } }"), "the button does nothing without script");
    assert!(styles.contains(".fl-embed-frame { position: relative; width: 100%; aspect-ratio: 16 / 9;"), "the box is 16:9 and as wide as the text");
    assert!(styles.contains(".fl-embed-play { position: absolute; inset: 0; width: 100%; height: 100%;"), "the button is the whole box");
    // the styles load nothing
    for forbidden in ["url(", "@import", "@font-face"] {
        assert!(!STYLES.contains(forbidden), "{forbidden}");
    }
}

#[test]
fn the_markup_is_one_text_every_time_and_a_page_is_no_post_to_read_again() {
    let embeds = vec![Embed { video: yt(ID), title: "One".into() }, Embed { video: Video::Vimeo { id: "123".into(), hash: None, start: None }, title: "Two".into() }];
    assert_eq!(render(&embeds[0]), render(&embeds[0].clone()));
    let page = insert("<p>Intro</p>\n<p>AZEMBED0Z</p>\n<p>AZEMBED1Z</p>", &embeds);
    assert_eq!(insert(&page, &embeds), page, "a second pass changes nothing");
    // the facade read as the text of a post holds no video: it is taken for no link and no frame
    let facade = insert("<p>AZEMBED0Z</p>", &embeds[..1]);
    let (text, again) = extract(&facade).unwrap();
    assert!(again.is_empty(), "{again:?}");
    assert_eq!(text, facade);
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
