//! The tiles of the bands: the cross of the front page and the damask, the rosette and the lattice of three products
//! (doc/templates/patterns, scripts/site_style/make_cross.py and the others).
use crate::docgen::heading_scale_test::FLORA;

fn tile(name: &str) -> String {
    std::fs::read_to_string(std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("templates/patterns").join(format!("{name}.svg")))
        .unwrap_or_else(|e| panic!("{name}.svg: {e}"))
}

fn numbers(s: &str) -> Vec<f64> {
    s.split(|c: char| !(c.is_ascii_digit() || c == '.' || c == '-')).filter(|t| !t.is_empty()).filter_map(|t| t.parse().ok()).collect()
}

/// (width, height) of the viewBox of a tile.
fn view_box(svg: &str) -> (f64, f64) {
    let vb = svg.split("viewBox=\"").nth(1).and_then(|r| r.split('"').next()).expect("viewBox");
    let n = numbers(vb);
    assert_eq!((n[0], n[1]), (0.0, 0.0), "{vb}");
    (n[2], n[3])
}

/// The polygons of a path that is only `M x,y L x,y ... Z` pieces.
fn polygons(d: &str) -> Vec<Vec<(f64, f64)>> {
    d.split('M')
        .filter(|p| !p.trim().is_empty())
        .map(|piece| {
            piece
                .trim_end_matches('Z')
                .split('L')
                .map(|pt| {
                    let (x, y) = pt.split_once(',').unwrap_or_else(|| panic!("{pt}"));
                    (x.parse().unwrap(), y.parse().unwrap())
                })
                .collect()
        })
        .collect()
}

fn dist_point_segment(p: (f64, f64), a: (f64, f64), b: (f64, f64)) -> f64 {
    let (dx, dy) = (b.0 - a.0, b.1 - a.1);
    let l2 = dx * dx + dy * dy;
    let t = if l2 > 0.0 { (((p.0 - a.0) * dx + (p.1 - a.1) * dy) / l2).clamp(0.0, 1.0) } else { 0.0 };
    ((p.0 - (a.0 + t * dx)).hypot(p.1 - (a.1 + t * dy))).abs()
}

fn orient(p: (f64, f64), q: (f64, f64), r: (f64, f64)) -> f64 {
    (q.0 - p.0) * (r.1 - p.1) - (q.1 - p.1) * (r.0 - p.0)
}

fn dist_segments(a: (f64, f64), b: (f64, f64), c: (f64, f64), d: (f64, f64)) -> f64 {
    if orient(a, b, c) * orient(a, b, d) < 0.0 && orient(c, d, a) * orient(c, d, b) < 0.0 {
        return 0.0;
    }
    dist_point_segment(a, c, d).min(dist_point_segment(b, c, d)).min(dist_point_segment(c, a, b)).min(dist_point_segment(d, a, b))
}

/// The smallest distance between the outlines of two sets of polygons.
fn distance(a: &[Vec<(f64, f64)>], b: &[Vec<(f64, f64)>]) -> f64 {
    let mut best = f64::INFINITY;
    for pa in a {
        for i in 0..pa.len() {
            let (p, q) = (pa[i], pa[(i + 1) % pa.len()]);
            for pb in b {
                for j in 0..pb.len() {
                    best = best.min(dist_segments(p, q, pb[j], pb[(j + 1) % pb.len()]));
                }
            }
        }
    }
    best
}

fn bbox(p: &[Vec<(f64, f64)>]) -> (f64, f64, f64, f64) {
    let mut r = (f64::INFINITY, f64::INFINITY, f64::NEG_INFINITY, f64::NEG_INFINITY);
    for &(x, y) in p.iter().flatten() {
        r = (r.0.min(x), r.1.min(y), r.2.max(x), r.3.max(y));
    }
    r
}

/// The polygons of one copy of a finished tile: every path between `<defs>` and the cell (the cross is one path, the damask 30).
fn copy_polygons(svg: &str) -> Vec<Vec<(f64, f64)>> {
    let defs = svg.split("<defs>").nth(1).and_then(|r| r.split("<g id=\"cell\"").next()).expect("the shapes of the copy");
    defs.split(" d=\"").skip(1).flat_map(|r| polygons(r.split('"').next().unwrap())).collect()
}

/// The places of the copies in the cell: the `<use>` of the shape (`#s` for the cross, `#m` for the damask).
fn places(svg: &str, id: &str) -> Vec<(f64, f64)> {
    svg.split(&format!("<use href=\"#{id}\" x=\""))
        .skip(1)
        .map(|r| {
            let n = numbers(r.split("/>").next().unwrap());
            (n[0], n[1])
        })
        .collect()
}

/// The cross tile: its copy, the places of the two copies in the cell, the size of the tile.
fn cross() -> (String, Vec<Vec<(f64, f64)>>, Vec<(f64, f64)>, (f64, f64)) {
    let svg = tile("front-cross");
    let polys = copy_polygons(&svg);
    let uses = places(&svg, "s");
    let wh = view_box(&svg);
    (svg, polys, uses, wh)
}

#[test]
fn every_new_tile_has_its_file_its_rule_and_the_size_in_the_rule_is_the_size_of_the_file() {
    for name in ["front-cross", "damask", "rosette", "lattice"] {
        let svg = tile(name);
        let (w, h) = view_box(&svg);
        assert!(svg.starts_with("<svg xmlns=\"http://www.w3.org/2000/svg\" viewBox=\"0 0 "), "{name}");
        assert!(svg.trim_end().ends_with("</svg>"), "{name}");
        assert!(svg.contains(&format!("width=\"{w}\" height=\"{h}\"")), "{name}");
        assert_eq!((w.fract(), h.fract()), (0.0, 0.0), "{name}: a tile of whole px repeats without a seam");
        let rule = FLORA
            .lines()
            .find(|l| l.starts_with(&format!("html[data-tile=\"{name}\"]")))
            .unwrap_or_else(|| panic!("no rule for {name}"));
        assert!(rule.contains(&format!("url(\"/ui/patterns/{name}.svg\")")), "{rule}");
        assert!(rule.contains(&format!("--fl-tile-size: {w}px {h}px;")), "{rule} is not the size of {name}.svg ({w} x {h})");
        // the stamp of the other bands: ink, light, shade; nine copies of the cell inside one filter that covers all nine
        assert!(svg.contains("#c6b279") && svg.contains("flood-color=\"#000\"") && svg.contains("flood-color=\"#fff\""), "{name}");
        assert!(svg.contains(&format!("<filter id=\"st\" filterUnits=\"userSpaceOnUse\" x=\"-{w}\" y=\"-{h}\" width=\"{}\" height=\"{}\"", 3.0 * w, 3.0 * h)), "{name}");
        let places: Vec<(f64, f64)> = svg
            .split("<use href=\"#cell\" x=\"")
            .skip(1)
            .map(|r| {
                let n = numbers(r.split("/>").next().unwrap());
                (n[0], n[1])
            })
            .collect();
        let mut want: Vec<(f64, f64)> = vec![];
        for i in [-1.0, 0.0, 1.0] {
            for j in [-1.0, 0.0, 1.0] {
                want.push((i * w, j * h));
            }
        }
        assert_eq!(places, want, "{name}: the nine cells");
        // balanced tags: a well-formed file
        for tag in ["defs", "g", "filter", "svg"] {
            assert_eq!(svg.matches(&format!("<{tag}>")).count() + svg.matches(&format!("<{tag} ")).count(), svg.matches(&format!("</{tag}>")).count(), "{name}: <{tag}>");
        }
    }
}

#[test]
fn the_cross_tile_is_seamless_from_its_geometry() {
    let (_svg, polys, uses, (w, h)) = cross();
    // two copies in the cell: one on the corner and one in the middle, the half-drop
    assert_eq!(uses, vec![(0.0, 0.0), (w / 2.0, h / 2.0)]);
    let (x0, y0, x1, y1) = bbox(&polys);
    assert!((x0 + x1).abs() < 2.0 && (y0 + y1).abs() < 2.0, "the symbol is centred on its place");
    // every copy of the lattice whose box touches the tile is one of the copies that the nine cells draw
    let drawn = |cx: f64, cy: f64| (-1..=1).any(|i| (-1..=1).any(|j| uses.iter().any(|&(ux, uy)| (cx - (ux + i as f64 * w)).abs() < 1e-9 && (cy - (uy + j as f64 * h)).abs() < 1e-9)));
    let mut touching = 0;
    for i in -4..=4 {
        for j in -4..=4 {
            for &(ux, uy) in &uses {
                let (cx, cy) = (ux + i as f64 * w, uy + j as f64 * h);
                if cx + x1 > 0.0 && cx + x0 < w && cy + y1 > 0.0 && cy + y0 < h {
                    touching += 1;
                    assert!(drawn(cx, cy), "the copy at ({cx}, {cy}) reaches into the tile and is not drawn: the edge would show a seam");
                }
            }
        }
    }
    assert!(touching >= 4, "{touching}");
    // the filter has room for the stamp round the nine cells' copies: a copy is not wider than a cell
    assert!(x1 - x0 <= w && y1 - y0 <= h);
}

#[test]
fn the_new_tiles_are_small() {
    let mut total = 0;
    for name in ["front-cross", "damask", "rosette", "lattice"] {
        let n = tile(name).len();
        assert!(n <= 60_000, "{name}.svg is {n} bytes: a tile above 60 KB needs a reason");
        total += n;
    }
    assert!(total <= 60_000, "the four new tiles are {total} bytes together");
}
