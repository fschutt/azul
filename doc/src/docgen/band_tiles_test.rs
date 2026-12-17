//! The tiles of the bands: the cross of the front page and the damask, the rosette and the lattice of three products
//! (doc/templates/patterns, scripts/site_style/make_cross.py and the others).
use super::product_page::tile_for;
use super::site_map::SiteMap;
use crate::docgen::heading_scale_test::FLORA;

const FRONT: &str = include_str!("../../templates/azlin-index.template.html");
const UI: &str = include_str!("../../templates/index.template.html");
const HORNS: &str = include_str!("../../templates/patterns/horns.svg");

/// The new tiles with the product that owns each (the front page names its tile in its own template).
const PRODUCT_TILES: [(&str, &str); 3] = [("damask", "storage"), ("rosette", "sdk"), ("lattice", "ci")];

/// The ids of the pages of the apps as the build gives them out: `app-<slug>` for every app in a group of the site map.
fn app_pages() -> Vec<String> {
    let map = super::apps::site_map();
    let ids: Vec<String> = map.products.iter().flat_map(|p| p.pages()).map(|p| p.id.clone()).filter(|id| id.starts_with("app-")).collect();
    assert!(ids.len() >= 15, "{ids:?}");
    ids
}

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

fn shifted(p: &[Vec<(f64, f64)>], dx: f64, dy: f64) -> Vec<Vec<(f64, f64)>> {
    p.iter().map(|poly| poly.iter().map(|&(x, y)| (x + dx, y + dy)).collect()).collect()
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

/// The smallest distance between a copy and its neighbour in the row (W to its right), and between a copy and every other neighbour of
/// the half-drop lattice a = (W, 0), b = (W/2, H/2).
fn lattice_gaps(polys: &[Vec<(f64, f64)>], w: f64, h: f64) -> (f64, f64, usize) {
    let (x0, y0, x1, y1) = bbox(polys);
    let (mut row, mut other, mut n) = (f64::INFINITY, f64::INFINITY, 0);
    for j in -4..=4 {
        for i in -4..=4 {
            let (vx, vy) = (i as f64 * w + j as f64 * w / 2.0, j as f64 * h / 2.0);
            if (i, j) == (0, 0) || vx < 0.0 || (vx == 0.0 && vy < 0.0) || vx > (x1 - x0) + 12.0 || vy.abs() > (y1 - y0) + 12.0 {
                continue;
            }
            let d = distance(polys, &shifted(polys, vx, vy));
            if (i, j) == (1, 0) {
                row = row.min(d);
            } else {
                other = other.min(d);
            }
            n += 1;
        }
    }
    (row, other, n)
}

/// 0.866 is a regular hexagon: the six neighbours of a copy are as far from it as each other.
fn spread(w: f64, h: f64) -> f64 {
    (w / 2.0).hypot(h / 2.0) / w
}

#[test]
fn the_front_page_wears_the_cross_and_no_other_page_does() {
    assert!(FRONT.contains("<html lang=\"en\" data-accent=\"green\" data-tile=\"front-cross\">"));
    // no page that a product owns (the pages of the site map, the apps and the pages without a band) takes the cross
    let map = SiteMap::embedded();
    let mut checked = 0;
    for product in &map.products {
        for page in product.pages() {
            assert_ne!(tile_for(&page.id).as_deref(), Some("front-cross"), "{}", page.id);
            checked += 1;
        }
    }
    assert!(checked > 10, "{checked}");
    for id in app_pages() {
        assert_ne!(tile_for(&id).as_deref(), Some("front-cross"), "{id}");
    }
    assert_ne!(tile_for("app-nothing-here").as_deref(), Some("front-cross"));
    assert_eq!(tile_for("overview"), None);
    // the products' own pages, as the build writes them
    for (path, html) in super::product_page::pages(&map) {
        assert!(!html.contains("front-cross"), "{path}");
    }
    // the files: the tile is in the folder and the stylesheet has the one rule that loads it
    assert_eq!(FLORA.matches("/ui/patterns/front-cross.svg").count(), 1);
    assert!(FLORA.contains("html[data-tile=\"front-cross\"] { --fl-tile: url(\"/ui/patterns/front-cross.svg\"); --fl-tile-size:"));
    // the old tile of the front page is the tile of the suite pages that are not the front page: it is still used
    assert_eq!(tile_for("workspace-apps").as_deref(), Some("horns"));
}

#[test]
fn storage_server_sync_sdk_and_wasm_ci_each_have_their_own_new_tile_and_no_other_page_has_it() {
    let map = SiteMap::embedded();
    for (name, product) in PRODUCT_TILES {
        let p = map.product(product).unwrap_or_else(|| panic!("{product}"));
        let ids: Vec<String> = p.pages().map(|p| p.id.clone()).collect();
        assert!(!ids.is_empty(), "{product}");
        for id in &ids {
            assert_eq!(tile_for(id).as_deref(), Some(name), "{id}: the band has the tile of its product");
        }
        // no page of any other product (and no app) has it
        for other in &map.products {
            if other.id == product {
                continue;
            }
            for page in other.pages() {
                assert_ne!(tile_for(&page.id).as_deref(), Some(name), "{}", page.id);
            }
        }
        for id in app_pages() {
            assert_ne!(tile_for(&id).as_deref(), Some(name), "{id}");
        }
        assert!(!FRONT.contains(&format!("data-tile=\"{name}\"")) && !UI.contains(&format!("data-tile=\"{name}\"")));
    }
    // the main page of each is written with its tile, the others with theirs
    for (path, html) in super::product_page::pages(&map) {
        let tile = tile_for(&path).unwrap_or_else(|| panic!("{path}"));
        assert!(html.contains(&format!("data-tile=\"{tile}\"")), "{path}");
    }
    // three different tiles, none of the old brocade tiles of these products, and the front page has neither of them
    let names: Vec<&str> = PRODUCT_TILES.iter().map(|t| t.0).collect();
    for old in ["flame", "wreath", "vine"] {
        assert!(!names.contains(&old));
        for product in &map.products {
            for page in product.pages() {
                assert_ne!(tile_for(&page.id).as_deref(), Some(old), "no page has the old tile {old}: {}", page.id);
            }
        }
    }
}

#[test]
fn pages_and_the_ui_framework_keep_their_tiles() {
    assert_eq!(tile_for("pages").as_deref(), Some("rauten"));
    assert_eq!(tile_for("pages-proxy").as_deref(), Some("rauten"));
    // the black band of Pages and its faint grey Rauten
    assert!(FLORA.contains("html[data-tile=\"rauten\"] { --fl-tile: url(\"/ui/patterns/rauten.svg\"); --fl-tile-size: 16px 52px; }"));
    assert!(FLORA.contains("html[data-tile=\"rauten\"] .hero::before,\nhtml[data-tile=\"rauten\"] .cta-band::after {\n    filter: grayscale(1);\n    opacity: 0.22;"));
    // /ui names no tile and keeps the fleur-de-lis of the framework
    assert!(!UI.contains("data-tile"));
    assert!(FLORA.contains(".ui-hero::before,\nhtml:has(.ui-hero) .cta-band::after {"));
    assert!(FLORA.contains("background-image: url(\"/ui/patterns/fleur.svg\"), url(\"/ui/patterns/grain.svg\");"));
    assert!(FLORA.contains("background-size: 62px 62px, 140px 140px;"));
    // the suite pages keep their horns
    assert_eq!(tile_for("workspace").as_deref(), Some("horns"));
}

/// The motif of each group of apps in doc/site_map.toml, with what the group is about.
const GROUP_MOTIFS: [(&str, &str, &str); 3] = [
    ("Workspace", "vine", "app-mail"),
    ("Collaboration", "wreath", "app-calendar"),
    ("Development", "horns", "app-code"),
];

#[test]
fn every_app_page_has_the_motif_of_its_group_and_each_motif_of_a_group_is_used() {
    let map = super::apps::site_map();
    let motifs = super::site_map::APP_MOTIFS;
    assert_eq!(motifs, ["flame", "wreath", "vine", "horns"]);
    let mut used: std::collections::BTreeMap<&str, usize> = Default::default();
    let mut pages = 0;
    for group in &map.app_groups {
        let motif = group.tile.as_deref().unwrap_or_else(|| panic!("the group {} has no tile", group.title));
        assert!(motifs.contains(&motif), "{}: {motif}", group.title);
        for app in &group.apps {
            let id = format!("app-{}", map.app_slug(&app.package));
            assert_eq!(tile_for(&id).as_deref(), Some(motif), "{id}: the band has the motif of the group {}", group.title);
            *used.entry(motif).or_default() += 1;
            pages += 1;
        }
    }
    assert!(pages >= 15, "{pages}");
    // wreath, vine and horns are each used by at least one group, and none by every page of the apps; the flame is a spare motif
    for motif in motifs.iter().filter(|m| **m != "flame") {
        let n = used.get(motif).copied().unwrap_or(0);
        assert!(n >= 1, "{motif} is on no app page");
        assert!(n < pages, "{motif} is on every app page");
    }
    assert!(!used.contains_key("flame"), "no group has the flame now");
    // the groups, as the owner's words were put into the map (a change of one is a change on purpose)
    for (title, motif, id) in GROUP_MOTIFS {
        assert_eq!(map.app_groups.iter().find(|g| g.title == title).and_then(|g| g.tile.as_deref()), Some(motif), "{title}");
        assert_eq!(tile_for(id).as_deref(), Some(motif), "{id}");
    }
    // an app that no group names, the suite pages and the apps list keep the horns
    assert_eq!(tile_for("app-nothing-here").as_deref(), Some("horns"));
    assert_eq!(tile_for("app-workspace").as_deref(), Some("horns"));
    assert_eq!(tile_for("workspace-apps").as_deref(), Some("horns"));
    // every page of an app that is in a group is one of the pages that the build writes (a hidden or unlinked app is written as workspace-apps)
    for id in app_pages() {
        assert!(motifs.contains(&tile_for(&id).unwrap().as_str()), "{id}");
    }
}

#[test]
fn a_motif_that_a_page_wears_has_its_file_and_its_rule_and_no_generated_app_medallion_is_left() {
    let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("templates/patterns");
    for motif in super::site_map::APP_MOTIFS {
        let svg = tile(motif);
        assert!(svg.starts_with("<svg xmlns=\"http://www.w3.org/2000/svg\" viewBox=\"0 0 88 88\""), "{motif}: 88 units, shown at the default 72 px");
        assert!(
            FLORA.contains(&format!("html[data-tile=\"{motif}\"] {{ --fl-tile: url(\"/ui/patterns/{motif}.svg\"); }}")),
            "{motif}: one rule, no size of its own"
        );
    }
    // the 33 tiles that were made for single apps are gone, and so are their rules
    let left: Vec<String> = std::fs::read_dir(&dir)
        .unwrap()
        .filter_map(|e| e.ok().map(|e| e.file_name().to_string_lossy().to_string()))
        .filter(|n| n.starts_with("app-") || n.starts_with("app_"))
        .collect();
    assert!(left.is_empty(), "{left:?}");
    assert!(!FLORA.contains("data-tile=\"app-") && !FLORA.contains("patterns/app-"), "a rule for a medallion of one app is left in flora.css");
    // no page names one in its html element, and every tile that the pages name has a file
    let map = super::apps::site_map();
    for id in app_pages() {
        let tile_name = tile_for(&id).unwrap();
        assert!(!tile_name.starts_with("app-"), "{id}");
        assert!(dir.join(format!("{tile_name}.svg")).exists(), "{id}: {tile_name}.svg");
    }
    assert!(map.app_groups.iter().all(|g| g.tile.is_some()));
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
fn the_cross_and_the_damask_are_a_zipper_the_six_neighbours_are_as_far_as_each_other_and_no_row_is_a_line() {
    for name in ["front-cross", "damask"] {
        let svg = tile(name);
        let polys = copy_polygons(&svg);
        let (w, h) = view_box(&svg);
        let (x0, _, x1, _) = bbox(&polys);
        let (row, other, n) = lattice_gaps(&polys, w, h);
        // the row neighbour and the two diagonal ones to the right (the left ones are the same distances); the one straight above is out of reach
        assert_eq!(n, 3, "{name}: {n} neighbours");
        // the diagonal neighbours stand as far as the two in the row (within 10 percent): a hexagonal half-drop, not a grid turned by 45 degrees
        let s = spread(w, h);
        assert!((0.9..=1.1).contains(&s), "{name}: the four diagonal neighbours are {s} times as far as the two in the row ({w} x {h})");
        assert!(h / 2.0 / w >= 0.8, "{name}: the drop is {}", h / 2.0 / w);
        // the copies of a row keep apart, so that no row reads as a line, and no two copies touch
        assert!(x1 - x0 < w, "{name}: a copy is {} px wide in a pitch of {w}", x1 - x0);
        assert!(row >= 6.0 - 1e-6, "{name}: the copies of a row are {row} px apart (the pitch was searched for 6)");
        assert!(other >= 1.5 - 1e-6, "{name}: two copies come as close as {other} px");
    }
}

#[test]
fn the_cross_is_at_least_one_and_a_half_times_as_dense_as_the_old_front_page_tile_and_no_copy_is_larger() {
    let (_svg, polys, uses, (w, h)) = cross();
    let per_mpx = uses.len() as f64 * 1e6 / (w * h);
    // the old tile (horns.svg): 88 units shown at 72 px, a medallion in the middle and one at each corner (two in all)
    let (ow, _) = view_box(HORNS);
    let shown = 72.0;
    let old = 2.0 * 1e6 / (shown * shown);
    assert_eq!(ow, 88.0);
    assert!(per_mpx >= 1.5 * old, "{per_mpx} copies per 1000 x 1000 px against {old}");
    // the ornament of the old tile: the quadrant of its medallion, mirrored (the extent of the numbers of its path)
    let q = HORNS.split("<g id=\"q_horns\">").nth(1).and_then(|r| r.split("</g>").next()).expect("the quadrant");
    let (mut mx, mut my) = (0.0f64, 0.0f64);
    for piece in q.split("d=\"").skip(1) {
        for pt in piece.split('"').next().unwrap().split(|c: char| c == 'M' || c == 'L' || c == 'Z').filter(|s| s.contains(',')) {
            let (x, y) = pt.trim().split_once(',').unwrap();
            mx = mx.max(x.parse::<f64>().unwrap());
            my = my.max(y.parse::<f64>().unwrap());
        }
    }
    let (ornament_w, ornament_h) = (2.0 * mx * shown / 88.0, 2.0 * my * shown / 88.0);
    let (x0, y0, x1, y1) = bbox(&polys);
    assert!(x1 - x0 <= ornament_w && y1 - y0 <= ornament_h, "a copy is {} x {} px, the old ornament {ornament_w} x {ornament_h}", x1 - x0, y1 - y0);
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
