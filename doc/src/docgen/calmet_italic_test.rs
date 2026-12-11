//! The italic of the site (doc/fonts/CalmetUI-Italic.ttf): the capital O, and the room before the ligatures of the letter f.
//!
//! The font is read here with the few tables the tests need (cmap, hmtx, loca, glyf, GSUB). The outlines are cut into straight
//! edges, and what a reader sees is measured on the edges: how far a letter leans, and the smallest gap between two letters
//! set side by side (the closest approach on any row of ink, as scripts/site_style/autokern.py measures it).

const ITALIC: &[u8] = include_bytes!("../../fonts/CalmetUI-Italic.ttf");
const REGULAR: &[u8] = include_bytes!("../../fonts/CalmetUI-Regular.ttf");
const FRONT_PAGE: &str = include_str!("../../templates/azlin-index.template.html");

/// The rows the gaps are measured on: from the baseline to the cap height, one every 10 units.
const ROWS: std::ops::RangeInclusive<i32> = 0..=71;

type Edge = ((f64, f64), (f64, f64));

fn u16_at(d: &[u8], o: usize) -> usize {
    u16::from_be_bytes([d[o], d[o + 1]]) as usize
}

fn i16_at(d: &[u8], o: usize) -> i32 {
    i16::from_be_bytes([d[o], d[o + 1]]) as i32
}

fn u32_at(d: &[u8], o: usize) -> usize {
    u32::from_be_bytes([d[o], d[o + 1], d[o + 2], d[o + 3]]) as usize
}

struct Face {
    data: &'static [u8],
}

impl Face {
    fn table(&self, tag: &str) -> &'static [u8] {
        let d = self.data;
        for i in 0..u16_at(d, 4) {
            let r = 12 + 16 * i;
            if &d[r..r + 4] == tag.as_bytes() {
                let (off, len) = (u32_at(d, r + 8), u32_at(d, r + 12));
                return &d[off..off + len];
            }
        }
        panic!("the font has no {tag} table");
    }

    /// The glyph the font draws for a character (0 is the .notdef box: the character is not in the font).
    fn glyph_of(&self, ch: char) -> usize {
        let cmap = self.table("cmap");
        let sub = (0..u16_at(cmap, 2))
            .map(|i| 4 + 8 * i)
            .find(|&r| u16_at(cmap, r) == 3 && u16_at(cmap, r + 2) == 1)
            .map(|r| u32_at(cmap, r + 4))
            .expect("a (3, 1) cmap");
        let t = &cmap[sub..];
        assert_eq!(u16_at(t, 0), 4, "cmap format");
        let seg2 = u16_at(t, 6);
        let c = ch as usize;
        let (ends, starts, deltas, ranges) = (14, 16 + seg2, 16 + 2 * seg2, 16 + 3 * seg2);
        for s in 0..seg2 / 2 {
            if c <= u16_at(t, ends + 2 * s) {
                if c < u16_at(t, starts + 2 * s) {
                    return 0;
                }
                let delta = u16_at(t, deltas + 2 * s);
                let range_offset = u16_at(t, ranges + 2 * s);
                if range_offset == 0 {
                    return (c + delta) & 0xFFFF;
                }
                let g = u16_at(t, ranges + 2 * s + range_offset + 2 * (c - u16_at(t, starts + 2 * s)));
                return if g == 0 { 0 } else { (g + delta) & 0xFFFF };
            }
        }
        0
    }

    fn advance(&self, g: usize) -> f64 {
        let hmtx = self.table("hmtx");
        let metrics = u16_at(self.table("hhea"), 34);
        u16_at(hmtx, 4 * g.min(metrics - 1)) as f64
    }

    /// The outline of a simple glyph as straight edges (a curve is cut in eight).
    fn edges(&self, g: usize) -> Vec<Edge> {
        let loca = self.table("loca");
        let long = i16_at(self.table("head"), 50) != 0;
        let (a, b) = if long {
            (u32_at(loca, 4 * g), u32_at(loca, 4 * g + 4))
        } else {
            (2 * u16_at(loca, 2 * g), 2 * u16_at(loca, 2 * g + 2))
        };
        let d = &self.table("glyf")[a..b];
        if d.is_empty() {
            return vec![];
        }
        let contours = i16_at(d, 0);
        assert!(contours >= 0, "glyph {g} is a composite glyph");
        let n = contours as usize;
        let ends: Vec<usize> = (0..n).map(|i| u16_at(d, 10 + 2 * i)).collect();
        let count = ends.last().map_or(0, |e| e + 1);
        let mut o = 12 + 2 * n + u16_at(d, 10 + 2 * n);
        let mut flags = Vec::with_capacity(count);
        while flags.len() < count {
            let f = d[o];
            o += 1;
            flags.push(f);
            if f & 8 != 0 {
                let repeat = d[o] as usize;
                o += 1;
                flags.extend(std::iter::repeat(f).take(repeat));
            }
        }
        let mut coords = |short: u8, same: u8| -> Vec<f64> {
            let mut v = 0i32;
            flags
                .iter()
                .map(|&f| {
                    if f & short != 0 {
                        let step = d[o] as i32;
                        o += 1;
                        v += if f & same != 0 { step } else { -step };
                    } else if f & same == 0 {
                        v += i16_at(d, o);
                        o += 2;
                    }
                    v as f64
                })
                .collect()
        };
        let xs = coords(2, 16);
        let ys = coords(4, 32);
        let mut out = Vec::new();
        let mut start = 0;
        for end in ends {
            let pts: Vec<(f64, f64, bool)> = (start..=end).map(|i| (xs[i], ys[i], flags[i] & 1 != 0)).collect();
            contour_edges(&pts, &mut out);
            start = end + 1;
        }
        out
    }

    /// The `liga` feature as (first glyph, the glyphs after it, the ligature), in the order the font prefers them.
    fn ligatures(&self) -> Vec<(usize, Vec<usize>, usize)> {
        let g = self.table("GSUB");
        let (features, lookups) = (u16_at(g, 6), u16_at(g, 8));
        let mut wanted = Vec::new();
        for i in 0..u16_at(g, features) {
            let r = features + 2 + 6 * i;
            if &g[r..r + 4] == b"liga" {
                let feature = features + u16_at(g, r + 4);
                wanted.extend((0..u16_at(g, feature + 2)).map(|k| u16_at(g, feature + 4 + 2 * k)));
            }
        }
        let mut out = Vec::new();
        for index in wanted {
            let lookup = lookups + u16_at(g, lookups + 2 + 2 * index);
            for s in 0..u16_at(g, lookup + 4) {
                let mut sub = lookup + u16_at(g, lookup + 6 + 2 * s);
                let mut kind = u16_at(g, lookup);
                if kind == 7 {
                    kind = u16_at(g, sub + 2);
                    sub += u32_at(g, sub + 4);
                }
                if kind != 4 {
                    continue;
                }
                let firsts = coverage(g, sub + u16_at(g, sub + 2));
                for (i, first) in firsts.into_iter().enumerate() {
                    let set = sub + u16_at(g, sub + 6 + 2 * i);
                    for l in 0..u16_at(g, set) {
                        let lig = set + u16_at(g, set + 2 + 2 * l);
                        let rest = (0..u16_at(g, lig + 2) - 1).map(|c| u16_at(g, lig + 4 + 2 * c)).collect();
                        out.push((first, rest, u16_at(g, lig)));
                    }
                }
            }
        }
        out
    }

    /// The glyphs of a text after the `liga` feature (no kerning: only what the letters are replaced by).
    fn shape(&self, text: &str) -> Vec<usize> {
        let glyphs: Vec<usize> = text.chars().map(|c| self.glyph_of(c)).collect();
        let ligatures = self.ligatures();
        let mut out = Vec::new();
        let mut i = 0;
        while i < glyphs.len() {
            let hit = ligatures
                .iter()
                .find(|(first, rest, _)| *first == glyphs[i] && glyphs[i + 1..].starts_with(rest));
            match hit {
                Some((_, rest, lig)) => {
                    out.push(*lig);
                    i += 1 + rest.len();
                }
                None => {
                    out.push(glyphs[i]);
                    i += 1;
                }
            }
        }
        out
    }

    /// The left and the right edge of the ink of a glyph on each row, `None` where it has no ink.
    fn ink(&self, g: usize) -> Vec<Option<(f64, f64)>> {
        let edges = self.edges(g);
        ROWS.map(|row| {
            let y = (row * 10) as f64 + 0.5;
            let xs: Vec<f64> = edges
                .iter()
                .filter(|((_, y1), (_, y2))| (y1 <= &y && &y < y2) || (y2 <= &y && &y < y1))
                .map(|((x1, y1), (x2, y2))| x1 + (y - y1) * (x2 - x1) / (y2 - y1))
                .collect();
            if xs.is_empty() {
                None
            } else {
                Some((xs.iter().cloned().fold(f64::MAX, f64::min), xs.iter().cloned().fold(f64::MIN, f64::max)))
            }
        })
        .collect()
    }

    /// The smallest gap between `left` and `right` set side by side, over the rows both have ink on, in units of 1/1000 em.
    fn smallest_gap(&self, left: usize, right: usize) -> f64 {
        let (a, b) = (self.ink(left), self.ink(right));
        let adv = self.advance(left);
        let gaps: Vec<f64> = a.iter().zip(&b).filter_map(|(a, b)| Some(adv - a.as_ref()?.1 + b.as_ref()?.0)).collect();
        assert!(gaps.len() >= 4, "{left} and {right} share no rows");
        gaps.into_iter().fold(f64::MAX, f64::min)
    }

    /// How far the ink of a glyph leans: the covariance of x and y over the variance of y, taken over the area of the outline.
    fn slant(&self, g: usize) -> f64 {
        let (mut area, mut cx, mut cy, mut iyy, mut ixy) = (0.0, 0.0, 0.0, 0.0, 0.0);
        for ((x1, y1), (x2, y2)) in self.edges(g) {
            let cross = x1 * y2 - x2 * y1;
            area += cross / 2.0;
            cx += (x1 + x2) * cross / 6.0;
            cy += (y1 + y2) * cross / 6.0;
            iyy += (y1 * y1 + y1 * y2 + y2 * y2) * cross / 12.0;
            ixy += (x1 * y2 + 2.0 * x1 * y1 + 2.0 * x2 * y2 + x2 * y1) * cross / 24.0;
        }
        let (cx, cy) = (cx / area, cy / area);
        (ixy / area - cx * cy) / (iyy / area - cy * cy)
    }
}

fn coverage(g: &[u8], at: usize) -> Vec<usize> {
    let n = u16_at(g, at + 2);
    match u16_at(g, at) {
        1 => (0..n).map(|i| u16_at(g, at + 4 + 2 * i)).collect(),
        _ => (0..n).flat_map(|i| u16_at(g, at + 4 + 6 * i)..=u16_at(g, at + 6 + 6 * i)).collect(),
    }
}

/// One closed contour of a TrueType outline (quadratic curves, implied points between two off-curve points) as straight edges.
fn contour_edges(pts: &[(f64, f64, bool)], out: &mut Vec<Edge>) {
    let n = pts.len();
    let mid = |a: (f64, f64, bool), b: (f64, f64, bool)| ((a.0 + b.0) / 2.0, (a.1 + b.1) / 2.0);
    let (start, order): ((f64, f64), Vec<usize>) = match pts.iter().position(|p| p.2) {
        Some(i) => ((pts[i].0, pts[i].1), (1..n).map(|k| (i + k) % n).collect()),
        None => (mid(pts[n - 1], pts[0]), (0..n).collect()),
    };
    let mut cur = start;
    let mut ctrl: Option<(f64, f64)> = None;
    let quad = |from: (f64, f64), c: (f64, f64), to: (f64, f64), out: &mut Vec<Edge>| {
        let mut prev = from;
        for i in 1..=8 {
            let t = i as f64 / 8.0;
            let m = 1.0 - t;
            let q = (m * m * from.0 + 2.0 * m * t * c.0 + t * t * to.0, m * m * from.1 + 2.0 * m * t * c.1 + t * t * to.1);
            out.push((prev, q));
            prev = q;
        }
    };
    for k in order {
        let p = pts[k];
        if p.2 {
            match ctrl.take() {
                Some(c) => quad(cur, c, (p.0, p.1), out),
                None => out.push((cur, (p.0, p.1))),
            }
            cur = (p.0, p.1);
        } else {
            if let Some(c) = ctrl {
                let m = ((c.0 + p.0) / 2.0, (c.1 + p.1) / 2.0);
                quad(cur, c, m, out);
                cur = m;
            }
            ctrl = Some((p.0, p.1));
        }
    }
    match ctrl {
        Some(c) => quad(cur, c, start, out),
        None => out.push((cur, start)),
    }
}

fn median(mut v: Vec<f64>) -> f64 {
    v.sort_by(|a, b| a.partial_cmp(b).unwrap());
    v[v.len() / 2]
}

fn italic() -> Face {
    Face { data: ITALIC }
}

fn regular() -> Face {
    Face { data: REGULAR }
}

/// The line under the title of the front page (`<p class="hero-subtitle">`), the text the owner saw the O in.
fn hero_line() -> String {
    let at = FRONT_PAGE.find("class=\"hero-subtitle\"").expect("the hero subtitle of the front page");
    let rest = &FRONT_PAGE[at..];
    let from = rest.find('>').unwrap() + 1;
    rest[from..rest[from..].find("</p>").unwrap() + from].to_string()
}

#[test]
fn every_letter_of_the_hero_line_is_drawn_by_the_italic_and_not_by_a_fallback() {
    let (it, rg) = (italic(), regular());
    let line = hero_line();
    assert!(line.len() > 20, "{line}");
    for ch in line.chars().filter(|c| !c.is_whitespace()) {
        assert_ne!(it.glyph_of(ch), 0, "{ch:?} of the hero line is not in the italic, a fallback font would draw it");
        assert_ne!(rg.glyph_of(ch), 0, "{ch:?} of the hero line is not in the regular");
    }
    // the O is a glyph with ink of its own, not the box of a missing letter
    assert!(!it.edges(it.glyph_of('O')).is_empty());
}

#[test]
fn the_o_of_the_italic_leans_like_the_other_capitals() {
    let it = italic();
    let others = median("BCEHIKMNRSTUXYZ".chars().map(|c| it.slant(it.glyph_of(c))).collect());
    let o = it.slant(it.glyph_of('O'));
    eprintln!("the O leans {o:.3}, the median of the other capitals {others:.3}");
    assert!(others > 0.2, "the capitals of the italic lean (median {others:.3})");
    assert!((o - others).abs() < 0.05, "the O leans {o:.3}, the median of the other capitals {others:.3}");
}

#[test]
fn a_letter_has_the_same_room_before_a_ligature_of_the_f_as_before_its_sibling() {
    let it = italic();
    let one = |text: &str| {
        let g = it.shape(text);
        assert_eq!(g.len(), 1, "{text} is set as one ligature glyph");
        g[0]
    };
    // f_f_i begins like f_f, f_l begins like f_i: a hook of the f hangs under the letter before it in both
    for (lig, sibling) in [("ffi", "ff"), ("fl", "fi")] {
        let (lig_glyph, sibling_glyph) = (one(lig), one(sibling));
        let too_far: Vec<String> = ('A'..='Z')
            .chain('a'..='z')
            .filter_map(|ch| {
                let g = it.glyph_of(ch);
                let extra = it.smallest_gap(g, lig_glyph) - it.smallest_gap(g, sibling_glyph);
                (extra.abs() > 80.0).then(|| format!("{ch} {extra:+.0}"))
            })
            .collect();
        assert!(too_far.is_empty(), "units of room before {lig} against {sibling}, more than 80 apart: {too_far:?}");
    }
    // the owner's word: "O ffice". The room before ffi is no more than the room before the e of "Oe", within 0.02 em
    let o = it.glyph_of('O');
    let before_ffi = it.smallest_gap(o, one("ffi"));
    let before_e = it.smallest_gap(o, it.glyph_of('e'));
    eprintln!("O before ffi {before_ffi:.0}, before ff {:.0}, before f {:.0}, before e {before_e:.0}", it.smallest_gap(o, one("ff")), it.smallest_gap(o, it.glyph_of('f')));
    assert!(before_ffi <= before_e + 20.0, "O before ffi {before_ffi:.0}, O before e {before_e:.0}");
}

#[test]
fn no_ligature_of_the_italic_is_the_glyph_of_the_upright() {
    let (it, rg) = (italic(), regular());
    for text in ["ff", "fi", "fl", "ffi", "ffl"] {
        let (a, b) = (it.shape(text), rg.shape(text));
        if a.len() == 1 && b.len() == 1 {
            assert_ne!(it.edges(a[0]), rg.edges(b[0]), "{text} in the italic has the outline of the upright");
        }
    }
}
