use azul::{
    callbacks::{
        ButtonOnClickCallbackType, CallbackType, DialogOnCloseCallbackType, RenderImageCallbackInfo,
        StandardDialogOnEventCallbackType,
    },
    css::PhysicalSizeU32,
    dialog::{FileDialog, FileOpenResult},
    dom::{LifecycleEvent, RenderImageCallback},
    error::{ResultU8VecEncodeImageError, ResultU8VecFileError},
    file::{FilePath, FileReadBytesResult},
    gl::{GlContextPtr, Texture},
    image::{Brush, ImageRef, RawImage, RawImageData, RawImageFormat},
    option::{OptionFileTypeList, OptionLifecycleEvent},
    prelude::*,
    vec::{F32VecRef, StringVec, U8VecRef},
    shells::ShellThemeScope,
    widgets::{
        AboutDialog, Button, CloseGuardEvent, CloseGuardEventKind, Dialog, DialogState,
        StandardDialogEvent, Titlebar,
    },
};
use picture::Ground;
use std::sync::Arc;

use azul_appkit::{
    about::AboutInfo,
    args::{AppArgs, AppSpec},
    files::{FileJob, FileOutcome},
    history::UndoHistory,
    l10n::{label, t, t_args, Arg},
    share::share_out,
    shortcuts::Shortcut,
    ui as kit,
};

/// The screens `--screen` opens; the first is the default.
const SCREENS: [&str; 3] = ["paint", "settings", "about"];

/// What azlin-appkit's parser and usage text know about AzPaint.
const SPEC: AppSpec = AppSpec {
    name: "AzPaint",
    binary: "AzPaint",
    summary: "a paint app for the mouse, a finger or a stylus: brush and metaball strokes",
    screens: &SCREENS,
    files_help: "an image to paint over (PNG, JPEG, WebP, GIF, BMP, TIFF)",
};

/// What the About dialog and the settings page say about AzPaint.
const ABOUT: AboutInfo = AboutInfo {
    name: "AzPaint",
    version: env!("CARGO_PKG_VERSION"),
    summary: "Paint with the mouse, a finger or a stylus (pressure, tilt and twist): brush or \
              metaball strokes over an imported picture, exported as PNG or SVG into the data \
              folder. Part of the Azlin apps, built with azul.",
    license: "MIT",
    app_folder: "paint",
};

/// The keyboard shortcuts the settings page lists (`Mod` = Cmd / Ctrl).
const SHORTCUTS: [Shortcut; 5] = [
    Shortcut::new("azpaint-menu-edit", "Mod+Z", "azpaint-undo"),
    Shortcut::new("azpaint-menu-edit", "Mod+Shift+Z", "azpaint-redo"),
    Shortcut::new("azpaint-menu-file", "Mod+O", "azpaint-shortcut-import"),
    Shortcut::new("azpaint-menu-file", "Mod+S", "azpaint-shortcut-export-png"),
    Shortcut::new("azpaint-menu-file", "Mod+Shift+S", "azpaint-shortcut-export-svg"),
];

mod autosave;
#[cfg(test)]
mod autosave_test;
mod l10n;
#[cfg(test)]
mod l10n_tests;
mod picture;
mod pointer;
#[cfg(test)]
mod pointer_test;
#[cfg(test)]
mod state_test;

/// Every DOM id and marker AzPaint sets, defined ONCE with the app's prefix
/// (`__azpaint_`, like the widgets' `__azul_`).
mod ids {
    use azul::str::String as AzString;

    /// The canvas: its id (scripts find it) and its marker (the callbacks
    /// find it to redraw it in place).
    pub const CANVAS: AzString = AzString::from_const_str("__azpaint_canvas");
    /// The pen-pressure meter in the header.
    pub const PRESSURE: AzString = AzString::from_const_str("__azpaint_pressure");
}

/// A line for scripts on stdout: `<KEY> <value>`.
fn say(line: &str) {
    println!("{line}");
}

/// `AZPAINT_STROKES <n>`: the strokes on the canvas, after every change.
fn say_strokes(state: &PaintState) {
    say(&format!("AZPAINT_STROKES {}", state.strokes.len()));
}

#[derive(Debug, Clone, Copy)]
struct StrokePoint {
    x: f32,
    y: f32,
    pressure: f32,
    tilt_x: f32,
    tilt_y: f32,
    barrel_roll_rad: f32,
}

#[derive(Clone)]
struct Stroke {
    points: Vec<StrokePoint>,
    color: ColorU,
    is_eraser: bool,
}

const BASE_RADIUS: f32 = 6.0;

const METABALL_SUPPORT: f32 = 2.0;
const METABALL_ISO: f32 = 0.5;
const METABALL_AA: f32 = 0.05;

fn metaball_kernel(q: f32) -> f32 {
    let s2 = METABALL_SUPPORT * METABALL_SUPPORT;
    if q.is_nan() || q >= s2 {
        return 0.0;
    }
    let t = 1.0 - q / s2;
    t * t * t
}
fn canvas_bg() -> ColorU {
    ColorU {
        r: 250,
        g: 250,
        b: 246,
        a: 255,
    }
}

fn dbg_ms() -> u128 {
    use std::sync::OnceLock;
    static START: OnceLock<std::time::Instant> = OnceLock::new();
    START
        .get_or_init(std::time::Instant::now)
        .elapsed()
        .as_millis()
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct PenHud {
    tilt_x_deg: i8,
    tilt_y_deg: i8,
    twist_deg: i16,
    is_eraser: bool,
}

/// What is on the canvas: a state of the history.
#[derive(Clone)]
struct Page {
    strokes: Vec<Stroke>,
    picture: Option<Arc<RawImage>>,
}

struct PaintState {
    strokes: Vec<Stroke>,
    /// The page before each edit (a stroke, a picture, a Clear): azlin-appkit's undo
    /// stack, shared by every Azlin app.
    history: UndoHistory<Page>,
    current: Option<Stroke>,
    color: ColorU,
    hud: Option<PenHud>,
    device_line: Option<String>,
    metaball_mode: bool,
    /// The picture under the strokes (straight RGBA8).
    background: Option<Arc<RawImage>>,
    /// What an import or an export came to, in the header until the next stroke.
    notice: Option<String>,
    /// The canvas's size as last drawn (logical px): an export while the settings cover it.
    canvas: Option<(u32, u32)>,
    rev: u64,
    last_pressure: f32,
    /// azlin-appkit's kit: settings (theme and mode remembered), the
    /// settings page, the data root.
    kit: RefAny,
    about_open: bool,
    /// Exports being written (data key, bytes, the `edits` they hold), reported when written.
    exports: Vec<(String, usize, u64)>,
    /// Bumps with every change of the drawing (a stroke, an undo, a redo, a Clear).
    edits: u64,
    /// The `edits` the last export that landed holds: the drawing is unexported while they
    /// differ, and closing the window asks first.
    exported_edits: u64,
    /// The window's close was held: the "Save changes?" question shows.
    asking_close: bool,
    /// "Save" on that question: the window closes once the PNG export landed.
    close_after_export: bool,
    /// A picture named on the command line, read once the window is up.
    picture_to_open: Option<std::path::PathBuf>,
    /// The `edits` the last autosave holds: the app leaves the foreground without writing again while they are
    /// the drawing's.
    autosaved_edits: u64,
    /// When the last autosave was written ([`pointer::now_ms`]), and whether one is on its way.
    autosaved_ms: u64,
    autosaving: bool,
    /// Which of the two pipes a phone's finger arrives in (touch, and the mouse the shell mirrors it into)
    /// owns the gesture in progress: the other one is its echo ([`pointer`]).
    gesture: pointer::Gesture,
}

impl PaintState {
    fn new() -> Self {
        Self {
            strokes: Vec::new(),
            history: UndoHistory::new("New"),
            current: None,
            color: ColorU {
                r: 30,
                g: 30,
                b: 40,
                a: 255,
            },
            hud: None,
            device_line: None,
            metaball_mode: true,
            background: None,
            notice: None,
            canvas: None,
            rev: 1,
            last_pressure: 0.0,
            kit: RefAny::new(()),
            about_open: false,
            exports: Vec::new(),
            edits: 0,
            exported_edits: 0,
            asking_close: false,
            close_after_export: false,
            picture_to_open: None,
            autosaved_edits: 0,
            autosaved_ms: 0,
            autosaving: false,
            gesture: pointer::Gesture::default(),
        }
    }

    /// The drawing changed since the last export that landed.
    fn unexported(&self) -> bool {
        self.edits != self.exported_edits
    }

    /// "Don't Save": the drawing is not wanted, so the next start does not bring it back, and nothing is left to ask about when the guard
    /// closes the window now.
    fn discard(&mut self) {
        self.asking_close = false;
        self.strokes.clear();
        self.edits += 1;
        self.exported_edits = self.edits;
    }

    /// An export of `key` (`size` bytes, the drawing as it is now) is on its way.
    fn export_started(&mut self, key: String, size: usize) {
        self.exports.push((key, size, self.edits));
    }

    /// The export of `key` was written (`ok`) or not: its size, when it was on its way.
    fn export_answered(&mut self, key: &str, ok: bool) -> Option<usize> {
        let at = self.exports.iter().position(|(k, _, _)| k == key)?;
        let (_, size, edits) = self.exports.remove(at);
        if ok {
            // Exports can land out of order: the newest drawing written counts.
            self.exported_edits = self.exported_edits.max(edits);
        }
        Some(size)
    }

    /// `--sample`: three strokes, so the canvas shows what the app does.
    fn load_sample(&mut self) {
        let colors = [
            ColorU::rgb(0x1e, 0x1e, 0x28),
            ColorU::rgb(0xc8, 0x3c, 0x32),
            ColorU::rgb(0x28, 0x78, 0xc8),
        ];
        for (row, color) in colors.into_iter().enumerate() {
            let y = 90.0 + row as f32 * 70.0;
            let points = (0..40)
                .map(|i| {
                    let t = i as f32 / 39.0;
                    StrokePoint {
                        x: 60.0 + t * 420.0,
                        y: y + (t * std::f32::consts::TAU).sin() * 18.0,
                        pressure: 0.25 + 0.6 * (t * std::f32::consts::PI).sin(),
                        tilt_x: 0.0,
                        tilt_y: 0.0,
                        barrel_roll_rad: 0.0,
                    }
                })
                .collect();
            self.strokes.push(Stroke {
                points,
                color,
                is_eraser: false,
            });
        }
        self.rev += 1;
    }

    /// The strokes on the canvas, with the one being drawn.
    fn all_strokes(&self) -> Vec<Stroke> {
        let mut all = self.strokes.clone();
        if let Some(cur) = self.current.as_ref() {
            all.push(cur.clone());
        }
        all
    }

    fn toggle_metaballs(&mut self) {
        self.set_metaballs(!self.metaball_mode);
    }

    /// Metaballs or brush strokes: the canvas is drawn again.
    fn set_metaballs(&mut self, on: bool) {
        self.metaball_mode = on;
        self.rev += 1;
    }

    fn page(&self) -> Page {
        Page {
            strokes: self.strokes.clone(),
            picture: self.background.clone(),
        }
    }

    fn show(&mut self, page: Page) {
        self.strokes = page.strokes;
        self.background = page.picture;
        self.rev += 1;
        self.edits += 1;
    }

    /// A picture under the strokes: one History step. A picture on an empty canvas is no work to
    /// lose yet; under strokes it changes the drawing.
    fn set_background(&mut self, img: RawImage) {
        self.commit_current();
        self.history.checkpoint("Picture", self.page());
        if !self.strokes.is_empty() || self.background.is_some() {
            self.edits += 1;
        }
        self.background = Some(Arc::new(img));
        self.rev += 1;
    }

    /// Whether the drawing is due to be written while the app runs: a crash loses the last
    /// seconds, not the drawing.
    fn autosave_due(&self, now_ms: u64) -> bool {
        self.edits != self.autosaved_edits
            && !self.autosaving
            && now_ms.saturating_sub(self.autosaved_ms) >= AUTOSAVE_EVERY_MS
    }

    fn begin_stroke(&mut self, p: StrokePoint, is_eraser: bool) {
        self.commit_current();
        self.notice = None;
        self.current = Some(Stroke {
            points: vec![p],
            color: self.color,
            is_eraser,
        });
        self.rev += 1;
    }

    fn extend_stroke(&mut self, p: StrokePoint) {
        if let Some(s) = self.current.as_mut() {
            s.points.push(p);
            self.rev += 1;
        }
    }

    fn end_stroke(&mut self) {
        self.commit_current();
        self.rev += 1;
    }

    /// The stroke being drawn joins the strokes: one History step.
    fn commit_current(&mut self) {
        if let Some(active) = self.current.take() {
            if !active.points.is_empty() {
                let label = if active.is_eraser { "Erase" } else { "Stroke" };
                self.history.checkpoint(label, self.page());
                self.strokes.push(active);
                self.edits += 1;
            }
        }
    }

    /// Back one step; whether there was one.
    fn undo(&mut self) -> bool {
        self.commit_current();
        let mut page = self.page();
        let undone = self.history.undo(&mut page);
        if undone {
            self.show(page);
        }
        undone
    }

    /// Forward one step; whether there was one.
    fn redo(&mut self) -> bool {
        self.commit_current();
        let mut page = self.page();
        let redone = self.history.redo(&mut page);
        if redone {
            self.show(page);
        }
        redone
    }

    /// Clear the canvas: one History step (nothing for an empty canvas).
    fn clear_all(&mut self) {
        self.current = None;
        if !self.strokes.is_empty() || self.background.is_some() {
            self.history.checkpoint("Clear", self.page());
            self.strokes.clear();
            self.background = None;
            self.edits += 1;
        }
        self.rev += 1;
    }
}

struct CanvasCache {
    paint: RefAny,
    texture: Option<Texture>,
    cpu_image: Option<ImageRef>,
    metaball_gpu: Option<MetaballGpu>,
    rendered_rev: u64,
    mb: MetaballField,
}

#[derive(Default)]
struct MetaballField {
    field: Vec<f32>,
    acc: Vec<[f32; 3]>,
    buf: Vec<u8>,
    size: (u32, u32),
    dabs: usize,
    strokes: usize,
    base_sig: (usize, usize),
}

fn brush_for(color: ColorU, pressure: f32) -> Brush {
    let mut b = Brush::create(color, BASE_RADIUS * pressure.max(0.05).min(1.0));
    b.hardness = 0.6;
    b.flow = 0.9;
    b.spacing = 0.2;
    b
}

fn rasterize_stroke<F: FnMut(f32, f32, f32, f32, Brush)>(
    stroke: &Stroke,
    bg: ColorU,
    mut paint: F,
) {
    let color = if stroke.is_eraser { bg } else { stroke.color };
    if stroke.points.len() == 1 {
        let p = stroke.points[0];
        paint(p.x, p.y, p.x, p.y, brush_for(color, p.pressure));
        return;
    }
    for seg in stroke.points.windows(2) {
        let (a, c) = (seg[0], seg[1]);
        paint(
            a.x,
            a.y,
            c.x,
            c.y,
            brush_for(color, (a.pressure + c.pressure) * 0.5),
        );
    }
}

fn smoothstep(e0: f32, e1: f32, x: f32) -> f32 {
    let t = ((x - e0) / (e1 - e0)).max(0.0).min(1.0);
    t * t * (3.0 - 2.0 * t)
}

fn composite_base(buf: &mut [u8], w: u32, h: u32, bg: ColorU, background: Option<&RawImage>) {
    let ground = Ground::new(bg, background, w, h);
    for (i, px) in buf.chunks_exact_mut(4).enumerate() {
        let [r, g, b] = ground.rgb(i % w as usize, i / w as usize);
        px.copy_from_slice(&[r, g, b, 255]);
    }
}

fn render_brush_cpu(
    strokes: &[Stroke],
    w: u32,
    h: u32,
    bg: ColorU,
    background: Option<&RawImage>,
) -> RawImage {
    let mut img =
        RawImage::create_rgba8(w, h, vec![0u8; (w as usize) * (h as usize) * 4], true);
    if let RawImageData::U8(ref mut v) = img.pixels {
        composite_base(v.as_mut(), w, h, bg, background);
    }
    for s in strokes {
        rasterize_stroke(s, bg, |x0, y0, x1, y1, b| {
            img.paint_stroke(x0, y0, x1, y1, b)
        });
    }
    img
}

/// The canvas on the CPU at `w` x `h`: metaballs (incrementally into `mb`)
/// or brush strokes, over the background. The canvas's CPU path and the PNG
/// export share it.
fn cpu_raster(
    mb: &mut MetaballField,
    strokes: &[Stroke],
    metaball_mode: bool,
    w: u32,
    h: u32,
    background: Option<&RawImage>,
) -> RawImage {
    let bg = canvas_bg();
    if metaball_mode {
        metaball_image(mb, strokes, w, h, bg, background)
    } else {
        render_brush_cpu(strokes, w, h, bg, background)
    }
}

/// The drawing as an SVG: the strokes, over the picture as it lies on a canvas of `w` x `h`.
/// `None` when the picture could not be encoded.
fn drawing_to_svg(strokes: &[Stroke], metaball_mode: bool, picture: Option<&RawImage>, (w, h): (u32, u32)) -> Option<String> {
    let Some(picture) = picture else {
        return Some(strokes_to_svg(strokes, metaball_mode));
    };
    let address = picture::data_address(picture)?;
    let (x, y, pw, ph) = picture::place(w as usize, h as usize, picture.width, picture.height);
    let bg = canvas_bg();
    let mut out = format!(
        "<svg xmlns=\"http://www.w3.org/2000/svg\" viewBox=\"0 0 {w} {h}\">\
         <rect width=\"{w}\" height=\"{h}\" fill=\"rgb({},{},{})\" />\
         <image x=\"{x}\" y=\"{y}\" width=\"{pw}\" height=\"{ph}\" preserveAspectRatio=\"none\" href=\"{address}\" />",
        bg.r, bg.g, bg.b
    );
    write_shapes(&mut out, strokes, metaball_mode);
    out.push_str("</svg>");
    Some(out)
}

fn strokes_to_svg(strokes: &[Stroke], metaball_mode: bool) -> String {
    use std::fmt::Write;

    let bg = canvas_bg();
    let mut min_x = f32::MAX;
    let mut min_y = f32::MAX;
    let mut max_x = f32::MIN;
    let mut max_y = f32::MIN;
    for s in strokes {
        for p in &s.points {
            let r = BASE_RADIUS * (0.4 + 0.6 * p.pressure.clamp(0.0, 1.0)) + 2.0;
            min_x = min_x.min(p.x - r);
            min_y = min_y.min(p.y - r);
            max_x = max_x.max(p.x + r);
            max_y = max_y.max(p.y + r);
        }
    }
    if min_x > max_x {
        min_x = 0.0;
        min_y = 0.0;
        max_x = 64.0;
        max_y = 64.0;
    }
    let (w, h) = ((max_x - min_x).max(1.0), (max_y - min_y).max(1.0));

    let mut out = String::with_capacity(strokes.len() * 128 + 256);
    let _ = write!(
        out,
        "<svg xmlns=\"http://www.w3.org/2000/svg\" viewBox=\"{:.1} {:.1} {:.1} {:.1}\">",
        min_x, min_y, w, h
    );
    let _ = write!(
        out,
        "<rect x=\"{:.1}\" y=\"{:.1}\" width=\"{:.1}\" height=\"{:.1}\" fill=\"rgb({},{},{})\" />",
        min_x, min_y, w, h, bg.r, bg.g, bg.b
    );
    write_shapes(&mut out, strokes, metaball_mode);
    out.push_str("</svg>");
    out
}

/// The strokes as SVG shapes.
fn write_shapes(out: &mut String, strokes: &[Stroke], metaball_mode: bool) {
    use std::fmt::Write;

    let bg = canvas_bg();
    for s in strokes {
        let col = if s.is_eraser { bg } else { s.color };
        let rgb = format!("rgb({},{},{})", col.r, col.g, col.b);
        if metaball_mode {
            for p in &s.points {
                let pr = p.pressure.clamp(0.0, 1.0);
                let r = BASE_RADIUS * (0.4 + 0.6 * pr);
                let tilt = (p.tilt_x * p.tilt_x + p.tilt_y * p.tilt_y)
                    .sqrt()
                    .clamp(0.0, 1.0);
                let (rx, ry) = (r * (1.0 + tilt), (r * (1.0 - 0.5 * tilt)).max(0.2));
                let angle_deg = (p.tilt_y.atan2(p.tilt_x) + p.barrel_roll_rad).to_degrees();
                let _ = write!(
                    out,
                    "<ellipse cx=\"{:.1}\" cy=\"{:.1}\" rx=\"{:.1}\" ry=\"{:.1}\" \
                     transform=\"rotate({:.1} {:.1} {:.1})\" fill=\"{}\" />",
                    p.x, p.y, rx, ry, angle_deg, p.x, p.y, rgb
                );
            }
        } else if s.points.len() == 1 {
            let p = &s.points[0];
            let r = BASE_RADIUS * (0.4 + 0.6 * p.pressure.clamp(0.0, 1.0));
            let _ = write!(
                out,
                "<circle cx=\"{:.1}\" cy=\"{:.1}\" r=\"{:.1}\" fill=\"{}\" />",
                p.x, p.y, r, rgb
            );
        } else {
            for seg in s.points.windows(2) {
                let (a, b) = (&seg[0], &seg[1]);
                let p_avg = ((a.pressure + b.pressure) * 0.5).clamp(0.0, 1.0);
                let width = 2.0 * BASE_RADIUS * (0.4 + 0.6 * p_avg);
                let _ = write!(
                    out,
                    "<line x1=\"{:.1}\" y1=\"{:.1}\" x2=\"{:.1}\" y2=\"{:.1}\" stroke=\"{}\" \
                     stroke-width=\"{:.1}\" stroke-linecap=\"round\" />",
                    a.x, a.y, b.x, b.y, rgb, width
                );
            }
        }
    }
}

fn apply_metaball_dab(
    field: &mut [f32],
    acc: &mut [[f32; 3]],
    wu: usize,
    hu: usize,
    (cr, cg, cb): (f32, f32, f32),
    p: &StrokePoint,
) -> (usize, usize, usize, usize) {
    let r = (BASE_RADIUS * (0.6 + p.pressure * 2.0)).max(2.0);
    let tilt_mag = (p.tilt_x * p.tilt_x + p.tilt_y * p.tilt_y).sqrt();
    let ecc = (tilt_mag / 60.0).max(0.0).min(0.85);
    let theta = p.tilt_y.atan2(p.tilt_x) + p.barrel_roll_rad;
    let ax = r * (1.0 + ecc * 1.6);
    let ay = (r * (1.0 - ecc * 0.5)).max(r * 0.35);
    let (st, ct) = theta.sin_cos();
    let reach = ax.max(ay) * METABALL_SUPPORT;
    let x0 = (p.x - reach).floor().max(0.0) as usize;
    let y0 = (p.y - reach).floor().max(0.0) as usize;
    let x1 = ((p.x + reach).ceil().max(0.0) as usize).min(wu);
    let y1 = ((p.y + reach).ceil().max(0.0) as usize).min(hu);
    for y in y0..y1 {
        for x in x0..x1 {
            let dx = x as f32 + 0.5 - p.x;
            let dy = y as f32 + 0.5 - p.y;
            let lx = dx * ct + dy * st;
            let ly = -dx * st + dy * ct;
            let q = (lx / ax) * (lx / ax) + (ly / ay) * (ly / ay);
            let c = metaball_kernel(q);
            if c <= 0.0 {
                continue;
            }
            let idx = y * wu + x;
            field[idx] += c;
            acc[idx][0] += c * cr;
            acc[idx][1] += c * cg;
            acc[idx][2] += c * cb;
        }
    }
    (x0, y0, x1, y1)
}

fn composite_metaball_region(
    buf: &mut [u8],
    field: &[f32],
    acc: &[[f32; 3]],
    w: u32,
    h: u32,
    bg: ColorU,
    background: Option<&RawImage>,
    bx: (usize, usize, usize, usize),
) {
    let (x0, y0, x1, y1) = bx;
    let wu = w as usize;
    let ground = Ground::new(bg, background, w, h);
    for y in y0..y1 {
        for x in x0..x1 {
            let i = y * wu + x;
            let o = i * 4;
            let [pr, pg, pb] = ground.rgb(x, y);
            let f = field[i];
            let a = smoothstep(METABALL_ISO - METABALL_AA, METABALL_ISO + METABALL_AA, f);
            if a > 0.0 {
                let (r, g, b) = (acc[i][0] / f, acc[i][1] / f, acc[i][2] / f);
                buf[o] = (pr as f32 * (1.0 - a) + r * a).round().max(0.0).min(255.0) as u8;
                buf[o + 1] = (pg as f32 * (1.0 - a) + g * a).round().max(0.0).min(255.0) as u8;
                buf[o + 2] = (pb as f32 * (1.0 - a) + b * a).round().max(0.0).min(255.0) as u8;
            } else {
                buf[o] = pr;
                buf[o + 1] = pg;
                buf[o + 2] = pb;
            }
            buf[o + 3] = 255;
        }
    }
}

fn metaball_image(
    mb: &mut MetaballField,
    strokes: &[Stroke],
    w: u32,
    h: u32,
    bg: ColorU,
    background: Option<&RawImage>,
) -> RawImage {
    let (wu, hu) = (w as usize, h as usize);
    let n = wu.saturating_mul(hu).max(1);
    let total_dabs: usize = strokes.iter().map(|s| s.points.len()).sum();
    let base_sig = background.map_or((0, 0), |img| match img.pixels {
        RawImageData::U8(ref v) => (v.as_ref().as_ptr() as usize, v.as_ref().len()),
        _ => (1, 0),
    });

    let rebuild = mb.size != (w, h)
        || mb.buf.len() != n * 4
        || total_dabs < mb.dabs
        || strokes.len() < mb.strokes
        || mb.base_sig != base_sig;
    if rebuild {
        mb.field = vec![0.0f32; n];
        mb.acc = vec![[0.0f32; 3]; n];
        mb.buf = vec![0u8; n * 4];
        mb.size = (w, h);
        mb.dabs = 0;
        mb.strokes = 0;
        mb.base_sig = base_sig;
    }

    let mut skip = mb.dabs;
    let mut boxes: Vec<(usize, usize, usize, usize)> = Vec::new();
    for st in strokes {
        if skip >= st.points.len() {
            skip -= st.points.len();
            continue;
        }
        let col = if st.is_eraser { bg } else { st.color };
        let col = (col.r as f32, col.g as f32, col.b as f32);
        for p in &st.points[skip..] {
            boxes.push(apply_metaball_dab(
                &mut mb.field,
                &mut mb.acc,
                wu,
                hu,
                col,
                p,
            ));
        }
        skip = 0;
    }

    if rebuild {
        composite_metaball_region(
            &mut mb.buf,
            &mb.field,
            &mb.acc,
            w,
            h,
            bg,
            background,
            (0, 0, wu, hu),
        );
    } else {
        for bx in boxes {
            composite_metaball_region(&mut mb.buf, &mb.field, &mb.acc, w, h, bg, background, bx);
        }
    }
    mb.dabs = total_dabs;
    mb.strokes = strokes.len();

    RawImage::create_rgba8(w, h, mb.buf.clone(), true)
}

const MAX_GPU_BALLS: usize = 128;

static METABALL_VS_BODY: &str = "
void main() {
    float x = (gl_VertexID >= 2) ? 1.0 : -1.0;
    float y = (gl_VertexID == 1 || gl_VertexID == 3) ? 1.0 : -1.0;
    gl_Position = vec4(x, y, 0.0, 1.0);
}";

static METABALL_FS_BODY: &str = "
precision highp float;
out vec4 oFragColor;
uniform vec2 uRes;
uniform int uCount;
uniform vec4 uBalls[128];   // xy = center (px, top-left), z = radius, w = angle
uniform vec4 uBalls2[128];  // x = eccentricity, yzw = color (0..1)
uniform vec3 uBg;
void main() {
    vec2 p = vec2(gl_FragCoord.x, uRes.y - gl_FragCoord.y);
    float field = 0.0;
    vec3 col = vec3(0.0);
    for (int i = 0; i < 128; i++) {
        if (i >= uCount) break;
        vec2 d = p - uBalls[i].xy;
        float r = uBalls[i].z;
        float ecc = uBalls2[i].x;
        float ax = r * (1.0 + ecc * 1.6);
        float ay = max(r * (1.0 - ecc * 0.5), r * 0.35);
        float ct = cos(uBalls[i].w);
        float st = sin(uBalls[i].w);
        vec2 l = vec2(d.x * ct + d.y * st, -d.x * st + d.y * ct);
        float q = (l.x / ax) * (l.x / ax) + (l.y / ay) * (l.y / ay);
        // Wyvill kernel: compact support, exactly zero at q = S^2.
        // Same constants as metaball_kernel() / METABALL_* on the CPU path.
        float t = max(0.0, 1.0 - q / 4.0);
        float c = t * t * t;
        field += c;
        col += c * uBalls2[i].yzw;
    }
    float a = clamp((field - 0.45) / 0.10, 0.0, 1.0);
    a = a * a * (3.0 - 2.0 * a);
    vec3 blob = (field > 0.0001) ? (col / field) : uBg;
    oFragColor = vec4(mix(uBg, blob, a), 1.0);
}";

/// Whether the shader has room for every point of the drawing. With more, the CPU draws it: the
/// shader would leave the oldest strokes out.
fn metaballs_fit_the_gpu(strokes: &[Stroke]) -> bool {
    strokes.iter().map(|s| s.points.len()).sum::<usize>() <= MAX_GPU_BALLS
}

struct MetaballGpu {
    program: u32,
    u_res: i32,
    u_count: i32,
    u_balls: i32,
    u_balls2: i32,
    u_bg: i32,
}

const GL_VERTEX_SHADER: u32 = 0x8B31;
const GL_FRAGMENT_SHADER: u32 = 0x8B30;
const GL_FRAMEBUFFER: u32 = 0x8D40;
const GL_COLOR_ATTACHMENT0: u32 = 0x8CE0;
const GL_TEXTURE_2D: u32 = 0x0DE1;
const GL_TRIANGLE_STRIP: u32 = 0x0005;

fn compile_metaball_gpu(gl: &GlContextPtr) -> Option<MetaballGpu> {
    let ver = gl.get_usable_glsl_version();
    let ver = ver.as_str();
    if ver.is_empty() {
        return None;
    }
    let vs_src = format!("#version {}\n{}", ver, METABALL_VS_BODY);
    let fs_src = format!("#version {}\n{}", ver, METABALL_FS_BODY);
    let vs = gl.create_shader(GL_VERTEX_SHADER);
    gl.shader_source(vs, StringVec::from_item(vs_src.as_str()));
    gl.compile_shader(vs);
    let fs = gl.create_shader(GL_FRAGMENT_SHADER);
    gl.shader_source(fs, StringVec::from_item(fs_src.as_str()));
    gl.compile_shader(fs);
    let program = gl.create_program();
    if program == 0 {
        return None;
    }
    gl.attach_shader(program, vs);
    gl.attach_shader(program, fs);
    gl.link_program(program);
    Some(MetaballGpu {
        program,
        u_res: gl.get_uniform_location(program, "uRes"),
        u_count: gl.get_uniform_location(program, "uCount"),
        u_balls: gl.get_uniform_location(program, "uBalls"),
        u_balls2: gl.get_uniform_location(program, "uBalls2"),
        u_bg: gl.get_uniform_location(program, "uBg"),
    })
}

fn render_metaballs_gpu(
    mgpu: &MetaballGpu,
    gl: &GlContextPtr,
    texture_id: u32,
    tw: u32,
    th: u32,
    strokes: &[Stroke],
    bg: ColorU,
) {
    let mut balls: Vec<f32> = Vec::new();
    let mut balls2: Vec<f32> = Vec::new();
    for s in strokes {
        let col = if s.is_eraser { bg } else { s.color };
        let (cr, cg, cb) = (
            col.r as f32 / 255.0,
            col.g as f32 / 255.0,
            col.b as f32 / 255.0,
        );
        for p in &s.points {
            let r = (BASE_RADIUS * (0.6 + p.pressure * 2.0)).max(2.0);
            let tilt = (p.tilt_x * p.tilt_x + p.tilt_y * p.tilt_y).sqrt();
            let ecc = (tilt / 60.0).max(0.0).min(0.85);
            let ang = p.tilt_y.atan2(p.tilt_x) + p.barrel_roll_rad;
            balls.extend_from_slice(&[p.x, p.y, r, ang]);
            balls2.extend_from_slice(&[ecc, cr, cg, cb]);
        }
    }
    let mut count = balls.len() / 4;
    if count > MAX_GPU_BALLS {
        let drop = (count - MAX_GPU_BALLS) * 4;
        balls.drain(0..drop);
        balls2.drain(0..drop);
        count = MAX_GPU_BALLS;
    }

    let fbo = gl.gen_framebuffers(1).get(0).into_option().unwrap_or(0);
    if fbo == 0 || texture_id == 0 || mgpu.program == 0 {
        return;
    }
    gl.bind_framebuffer(GL_FRAMEBUFFER, fbo);
    gl.framebuffer_texture_2d(
        GL_FRAMEBUFFER,
        GL_COLOR_ATTACHMENT0,
        GL_TEXTURE_2D,
        texture_id,
        0,
    );
    gl.viewport(0, 0, tw as i32, th as i32);
    gl.use_program(mgpu.program);
    gl.uniform_2fv(mgpu.u_res, F32VecRef::from(&[tw as f32, th as f32][..]));
    gl.uniform_1i(mgpu.u_count, count as i32);
    if count > 0 {
        gl.uniform_4fv(mgpu.u_balls, F32VecRef::from(&balls[..]));
        gl.uniform_4fv(mgpu.u_balls2, F32VecRef::from(&balls2[..]));
    }
    gl.uniform_3fv(
        mgpu.u_bg,
        F32VecRef::from(
            &[
                bg.r as f32 / 255.0,
                bg.g as f32 / 255.0,
                bg.b as f32 / 255.0,
            ][..],
        ),
    );
    gl.draw_arrays(GL_TRIANGLE_STRIP, 0, 4);
    gl.bind_framebuffer(GL_FRAMEBUFFER, 0u32);
    gl.delete_framebuffers((&[fbo][..]).into());
}

extern "C" fn render_canvas(mut data: RefAny, mut info: RenderImageCallbackInfo) -> ImageRef {
    let size = info.get_bounds().get_logical_size();
    let (w, h) = (size.width.max(1.0) as u32, size.height.max(1.0) as u32);
    let dbg = std::env::var("AZ_PAINT_DEBUG").is_ok();
    let t0 = dbg.then(std::time::Instant::now);
    let rev_before = dbg
        .then(|| {
            data.downcast_ref::<CanvasCache>()
                .map(|c| c.rendered_rev)
                .unwrap_or(0)
        })
        .unwrap_or(0);
    let placeholder = ImageRef::null_image(
        w as usize,
        h as usize,
        RawImageFormat::RGBA8,
        U8VecRef::from(&[][..]),
    );
    let out = render_canvas_inner(&mut data, &mut info, w, h).unwrap_or(placeholder);
    if let Some(t0) = t0 {
        let rev_after = data
            .downcast_ref::<CanvasCache>()
            .map(|c| c.rendered_rev)
            .unwrap_or(0);
        eprintln!(
            "[paint] t={}ms render_canvas {}x{} took {:?} ({})",
            dbg_ms(),
            w,
            h,
            t0.elapsed(),
            if rev_after != rev_before {
                "RASTER"
            } else {
                "cache-hit"
            },
        );
    }
    out
}

fn render_canvas_inner(
    data: &mut RefAny,
    info: &mut RenderImageCallbackInfo,
    w: u32,
    h: u32,
) -> Option<ImageRef> {
    let mut cache = data.downcast_mut::<CanvasCache>()?;
    let cache = &mut *cache;

    let (rev, strokes, metaball_mode, background) = {
        let mut paint = cache.paint.downcast_mut::<PaintState>()?;
        paint.canvas = Some((w, h));
        (
            paint.rev,
            paint.all_strokes(),
            paint.metaball_mode,
            paint.background.clone(),
        )
    };

    let bg = canvas_bg();
    let bg_ref = background.as_deref();

    let gl = info.get_gl_context().into_option();
    let gl_usable = gl.as_ref().map_or(false, |g| g.is_gl_usable());
    if metaball_mode && gl_usable && background.is_none() && cache.metaball_gpu.is_none() {
        if let Some(g) = gl.as_ref() {
            cache.metaball_gpu = compile_metaball_gpu(g);
        }
    }
    let use_gpu = background.is_none()
        && gl_usable
        && (!metaball_mode || (cache.metaball_gpu.is_some() && metaballs_fit_the_gpu(&strokes)));

    if use_gpu {
        let gl = gl.unwrap();
        let need_alloc = match cache.texture.as_ref() {
            Some(t) => t.size.width != w || t.size.height != h,
            None => true,
        };
        if need_alloc {
            let tex = Texture::allocate_rgba8(
                gl.clone(),
                PhysicalSizeU32 {
                    width: w,
                    height: h,
                },
                bg,
            );
            cache.texture = Some(tex);
            cache.rendered_rev = 0;
        }
        if cache.rendered_rev != rev {
            if metaball_mode {
                let tid = cache.texture.as_ref().map(|t| t.texture_id).unwrap_or(0);
                if let Some(mgpu) = cache.metaball_gpu.as_ref() {
                    render_metaballs_gpu(mgpu, &gl, tid, w, h, &strokes, bg);
                }
            } else if let Some(tex) = cache.texture.as_mut() {
                tex.clear();
                for s in &strokes {
                    rasterize_stroke(s, bg, |x0, y0, x1, y1, b| {
                        tex.paint_stroke(x0, y0, x1, y1, b)
                    });
                }
            }
            cache.rendered_rev = rev;
            say(&format!("AZPAINT_RASTER {rev}"));
        }
        return cache
            .texture
            .as_ref()
            .map(|t| ImageRef::gl_texture(t.clone()));
    }

    let cached = cache.cpu_image.as_ref().map(|img| {
        let s = img.get_size();
        (s.width as u32, s.height as u32)
    });
    if cpu_canvas_needs_raster(cache.rendered_rev, rev, cached, (w, h)) {
        let img = cpu_raster(&mut cache.mb, &strokes, metaball_mode, w, h, bg_ref);
        cache.cpu_image = ImageRef::create_rawimage(img).into_option();
        cache.rendered_rev = rev;
        say(&format!("AZPAINT_RASTER {rev}"));
    }
    cache.cpu_image.clone()
}

fn cpu_canvas_needs_raster(rendered_rev: u64, rev: u64, cached: Option<(u32, u32)>, target: (u32, u32)) -> bool {
    rendered_rev != rev || cached != Some(target)
}

extern "C" fn merge_cache(mut new_data: RefAny, mut old_data: RefAny) -> RefAny {
    let (tex, img, rev, mgpu, mb) = match old_data.downcast_mut::<CanvasCache>() {
        Some(mut old) => (
            old.texture.clone(),
            old.cpu_image.clone(),
            old.rendered_rev,
            old.metaball_gpu.take(),
            core::mem::take(&mut old.mb),
        ),
        None => return new_data,
    };
    if let Some(mut new) = new_data.downcast_mut::<CanvasCache>() {
        new.texture = tex;
        new.cpu_image = img;
        new.rendered_rev = rev;
        new.metaball_gpu = mgpu;
        new.mb = mb;
    }
    new_data
}

/// The bar over the canvas: flat's dark bar (one band with the title row);
/// under flora a leaf under flora's window chrome, in its ink and its hand.
const HEADER: &str = "display: flex; background: #2b2b2b; color: white; padding: 12px 20px; \
                      flex-direction: row; align-items: center; font-family: sans-serif; \
                      font-size: 16px; @theme(flora) { background: \
                      system:window-background; color: system:text; font-family: system:ui; \
                      border-bottom: 1px solid system:separator; }";
const CANVAS: &str = "flex-grow: 1; position: relative; overflow: hidden;";
const ROOT: &str = "display: flex; flex-direction: column; height: 100%; margin: 0px;";
/// The column in the theme scope: the title row, the header, the canvas.
const COLUMN: &str = "display: flex; flex-direction: column; flex-grow: 1; min-height: 0px;";

/// The window width under which the screen is a phone's (portrait): the header says what the
/// strokes are and nothing about a pen (a stylus's live values are a tablet's), and the commands
/// the menu bar holds on a desktop - a phone has no menu bar - are keys under the canvas.
const COMPACT_WIDTH: f32 = 600.0;
/// The keys under the canvas of a phone, in the header's dark.
const TOOLBAR: &str = "display: flex; flex-direction: row; justify-content: space-around; \
                       align-items: center; flex-shrink: 0; padding: 6px 8px; background: #2b2b2b; \
                       @theme(flora) { background: system:window-background; border-top: 1px \
                       solid system:separator; }";

/// A key of the phone's toolbar: an icon, named for a screen reader.
fn tool(data: &RefAny, icon: &str, name: &str, on_click: ButtonOnClickCallbackType) -> Dom {
    Button::create("")
        .with_icon(icon)
        .with_on_click(data.clone(), on_click)
        .dom()
        .with_accessibility_name(label(name))
}

/// The keys of the phone's toolbar: undo, redo, clear, the effect, the export, the settings.
fn toolbar(data: &RefAny) -> Dom {
    Dom::create_div()
        .with_css(TOOLBAR)
        .with_child(tool(data, "undo", "azpaint-undo", on_undo as ButtonOnClickCallbackType))
        .with_child(tool(data, "redo", "azpaint-redo", on_redo as ButtonOnClickCallbackType))
        .with_child(tool(data, "delete", "azpaint-clear", on_clear as ButtonOnClickCallbackType))
        .with_child(tool(
            data,
            "auto_fix_high",
            "azpaint-toggle-effect",
            on_toggle_mode as ButtonOnClickCallbackType,
        ))
        .with_child(tool(data, "save_alt", "azpaint-export-png", on_export as ButtonOnClickCallbackType))
        .with_child(tool(data, "settings", "azpaint-settings", on_settings_open as ButtonOnClickCallbackType))
}

/// The app theme is flora or a spin of it ("flora:green").
fn is_flora(theme: &str) -> bool {
    theme == "flora" || theme.starts_with("flora:")
}

extern "C" fn layout(mut data: RefAny, info: LayoutCallbackInfo) -> Dom {
    // A phone's portrait screen (the answer is recorded: a rotation that flips it builds the
    // window again).
    let compact = info.window_width_less_than(COMPACT_WIDTH);
    // Reading the theme makes a switch rebuild the window (the title row is
    // flora's own chrome under flora).
    let flora = is_flora(info.get_theme().as_str());
    let (n_strokes, metaballs, hud, device_line, last_pressure) = data
        .downcast_ref::<PaintState>()
        .map(|s| {
            (
                s.strokes.len(),
                s.metaball_mode,
                s.hud,
                s.device_line.clone(),
                s.last_pressure,
            )
        })
        .unwrap_or((0, true, None, None, 0.0));

    let mode_label = t(if metaballs { "azpaint-effect-metaballs" } else { "azpaint-effect-brush" });
    let strokes = t_args(
        "azpaint-header",
        &[("count", Arg::from(n_strokes)), ("effect", Arg::from(mode_label))],
    );
    let notice = data.downcast_ref::<PaintState>().and_then(|s| s.notice.clone());
    let title = match (notice, device_line) {
        (Some(notice), _) => notice,
        (None, Some(dev)) => format!("{strokes}  \u{b7}  {dev}"),
        (None, None) => strokes,
    };
    let mut header = Dom::create_div()
        .with_css(HEADER)
        .with_child(Dom::create_p_with_text(title.as_str()));
    header.add_child(Dom::create_div().with_css("flex-grow: 1;"));
    match hud {
        // A phone says nothing of a pen that is not there (the sentence is longer than the screen).
        None if compact => {}
        Some(h) => {
            header.add_child(Dom::create_p_with_text(pen_line(h)));
        }
        None => {
            header.add_child(Dom::create_p_with_text(label("azpaint-no-pen")));
        }
    }
    if !compact || hud.is_some() {
        header.add_child(
            Dom::create_div()
                .with_css("width: 140px; margin-left: 12px;")
                .with_child(
                    azul::widgets::ProgressBar::create(last_pressure)
                        .with_height(azul::css::PixelValue::px(12.0))
                        .dom()
                        .with_marker(azul::option::OptionString::Some(ids::PRESSURE)),
                ),
        );
    }

    let cache = RefAny::new(CanvasCache {
        paint: data.clone(),
        texture: None,
        cpu_image: None,
        metaball_gpu: None,
        rendered_rev: 0,
        mb: MetaballField::default(),
    });

    let canvas = Dom::create_image(ImageRef::callback(
        RenderImageCallback::create(render_canvas).to_core(),
        cache.clone(),
    ))
    .with_css(CANVAS)
    .with_id(ids::CANVAS)
    .with_marker(azul::option::OptionString::Some(ids::CANVAS))
    .with_dataset(OptionRefAny::Some(cache))
    .with_merge_callback(merge_cache)
    .with_callback(
        EventFilter::Hover(HoverEventFilter::MouseDown),
        data.clone(),
        on_mouse_down,
    )
    // Movement: `MouseMove` (W3C `mouseover` fires once, on entry - with it
    // the strokes got no points between press and release).
    .with_callback(
        EventFilter::Hover(HoverEventFilter::MouseMove),
        data.clone(),
        on_mouse_move,
    )
    .with_callback(
        EventFilter::Hover(HoverEventFilter::MouseUp),
        data.clone(),
        on_mouse_up,
    )
    .with_callback(
        EventFilter::Hover(HoverEventFilter::TouchStart),
        data.clone(),
        on_touch_down,
    )
    .with_callback(
        EventFilter::Hover(HoverEventFilter::TouchMove),
        data.clone(),
        on_touch_move,
    )
    .with_callback(
        EventFilter::Hover(HoverEventFilter::TouchEnd),
        data.clone(),
        on_touch_up,
    )
    .with_callback(
        EventFilter::Hover(HoverEventFilter::MouseLeave),
        data.clone(),
        on_pointer_gone,
    )
    .with_callback(
        EventFilter::Hover(HoverEventFilter::PenLeave),
        data.clone(),
        on_pointer_gone,
    );

    use azul::menu::{Menu, MenuItem, StringMenuItem};
    let action = |name: &str, cb: CallbackType| {
        MenuItem::string(StringMenuItem::create(label(name)).with_callback(data.clone(), cb))
    };
    let action_with_accel = |name: &str, cb: CallbackType, keys: &[azul::dom::VirtualKeyCode]| {
        let mut item = StringMenuItem::create(label(name)).with_callback(data.clone(), cb);
        item.accelerator =
            azul::option::OptionVirtualKeyCodeCombo::Some(azul::dom::VirtualKeyCodeCombo {
                keys: keys.to_vec().into(),
            });
        MenuItem::string(item)
    };
    use azul::dom::VirtualKeyCode as K;
    let menu = Menu::create(vec![
        MenuItem::string(StringMenuItem::create(label("azpaint-menu-file")).with_children(vec![
            action_with_accel("azpaint-import-image-menu", on_import, &[K::LWin, K::O]),
            action_with_accel("azpaint-export-png", on_export, &[K::LWin, K::S]),
            action_with_accel("azpaint-export-svg", on_export_svg, &[K::LWin, K::LShift, K::S]),
        ])),
        MenuItem::string(StringMenuItem::create(label("azpaint-menu-edit")).with_children(vec![
            action_with_accel("azpaint-undo", on_undo, &[K::LWin, K::Z]),
            action_with_accel("azpaint-redo", on_redo, &[K::LWin, K::LShift, K::Z]),
            action("azpaint-clear", on_clear),
        ])),
        MenuItem::string(StringMenuItem::create(label("azpaint-menu-view")).with_children(vec![action(
            "azpaint-toggle-effect",
            on_toggle_mode,
        )])),
        MenuItem::string(StringMenuItem::create(label("azpaint-menu-help")).with_children(vec![
            action("azpaint-settings", on_settings_open),
            action("azpaint-about", on_about_open),
        ])),
    ]);

    let ctx_menu = Menu::create(vec![
        MenuItem::string(
            StringMenuItem::create(label("azpaint-metaballs-mode")).with_callback(data.clone(), on_set_metaballs),
        ),
        MenuItem::string(
            StringMenuItem::create(label("azpaint-normal-mode")).with_callback(data.clone(), on_set_brush),
        ),
    ]);
    let canvas = canvas.with_context_menu(ctx_menu.clone());

    let (kit_ref, about_open, unexported, asking_close) = data
        .downcast_ref::<PaintState>()
        .map(|s| (s.kit.clone(), s.about_open, s.unexported(), s.asking_close))
        .unwrap_or((RefAny::new(()), false, false, false));
    let mut column = Dom::create_div().with_css(COLUMN).with_child(title_row(flora));
    if kit::settings_open(&kit_ref) {
        // azlin-appkit's settings page: Appearance (remembered), Data,
        // Shortcuts, About.
        column.add_child(kit::settings_page(&kit_ref, Vec::new()));
    } else {
        column.add_child(header);
        column.add_child(canvas);
        // A phone has no menu bar in any orientation (the commands it holds are these keys), and a
        // narrow window of any machine has too little room for the header and a menu.
        if compact || cfg!(any(target_os = "android", target_os = "ios")) {
            column.add_child(toolbar(&data));
        }
        if about_open {
            column.add_child(about_dialog(&data));
        }
    }
    // The theme's ground, ink and hand around everything (the settings page
    // and the About dialog inherit them, flora's scrollbars come with it).
    let mut body = Dom::create_body().with_css(ROOT);
    // The keys under the canvas hold what the menu bar holds, so a phone's screen, and any window as
    // narrow, has no menu bar above the header.
    if !(compact || cfg!(any(target_os = "android", target_os = "ios"))) {
        body = body.with_menu_bar(menu);
    }
    body.with_context_menu(ctx_menu)
        .with_child(
            ShellThemeScope::create(
                // A drawing not exported yet asks "Save changes?" before the window closes;
                // Save exports it as a PNG and closes once that landed.
                kit::close_guard(column, &t("azpaint-drawing"))
                    .with_dirty(unexported)
                    .with_asking(asking_close)
                    .with_on_event(data.clone(), on_close_guard)
                    .dom(),
            )
            .dom(),
        )
        .with_callback(
            EventFilter::Window(WindowEventFilter::VirtualKeyDown),
            data.clone(),
            on_key,
        )
}

/// The close guard: a close was asked while the drawing is unexported, or the question was
/// answered (Save exports the PNG and closes once it landed, `on_files_done`).
extern "C" fn on_close_guard(mut data: RefAny, mut info: CallbackInfo, event: CloseGuardEvent) -> Update {
    let kind = event.kind;
    if let Some(mut s) = data.downcast_mut::<PaintState>() {
        match kind {
            CloseGuardEventKind::Ask => s.asking_close = true,
            CloseGuardEventKind::Save => {
                s.asking_close = false;
                s.close_after_export = true;
            }
            CloseGuardEventKind::Discard => s.discard(),
            CloseGuardEventKind::Cancel => s.asking_close = false,
        }
    }
    if matches!(kind, CloseGuardEventKind::Discard) {
        autosave_now(&data, &mut info);
    }
    if matches!(kind, CloseGuardEventKind::Save) {
        export_png(&data, &mut info);
    }
    Update::RefreshDom
}

/// Help > About AzPaint: azul's standard AboutDialog in a modal Dialog.
fn about_dialog(data: &RefAny) -> Dom {
    let about = AboutDialog::create(ABOUT.name, ABOUT.version)
        .with_icon("brush")
        .with_description(azul_appkit::l10n::app_word(ABOUT.name, "about-summary", ABOUT.summary))
        .with_copyright(label("azpaint-mit-license"))
        .with_credit("azul", "MIT")
        .with_on_event(data.clone(), on_about_event as StandardDialogOnEventCallbackType)
        .dom();
    Dialog::create(about)
        .with_title(label("azpaint-about"))
        .with_open(true)
        .with_modal(true)
        .with_close_button(true)
        .with_on_close(data.clone(), on_about_close as DialogOnCloseCallbackType)
        .dom()
}

fn close_about(data: &mut RefAny) -> Update {
    match data.downcast_mut::<PaintState>() {
        Some(mut s) if s.about_open => {
            s.about_open = false;
            Update::RefreshDom
        }
        _ => Update::DoNothing,
    }
}

extern "C" fn on_about_event(mut data: RefAny, _info: CallbackInfo, _event: StandardDialogEvent) -> Update {
    close_about(&mut data)
}

extern "C" fn on_about_close(mut data: RefAny, _info: CallbackInfo, _state: DialogState) -> Update {
    close_about(&mut data)
}

extern "C" fn on_about_open(mut data: RefAny, _info: CallbackInfo) -> Update {
    let Some(mut s) = data.downcast_mut::<PaintState>() else {
        return Update::DoNothing;
    };
    kit::close_settings(&s.kit);
    s.about_open = true;
    Update::RefreshDom
}

/// File > Settings / Help > Keyboard Shortcuts: the kit's settings page.
extern "C" fn on_settings_open(mut data: RefAny, _info: CallbackInfo) -> Update {
    let Some(mut s) = data.downcast_mut::<PaintState>() else {
        return Update::DoNothing;
    };
    s.about_open = false;
    kit::open_settings(&s.kit, None);
    Update::RefreshDom
}

/// The window's keys: the kit's (Mod+, the settings, F1 the shortcuts,
/// Escape closes them), Escape closes About. Undo, redo, import and export
/// are the menu items' accelerators.
extern "C" fn on_key(mut data: RefAny, mut info: CallbackInfo) -> Update {
    let Some(kit_ref) = data.downcast_ref::<PaintState>().map(|s| s.kit.clone()) else {
        return Update::DoNothing;
    };
    if let Some(update) = kit::handle_key(&kit_ref, &mut info) {
        return update;
    }
    let key = info.get_current_keyboard_state().current_virtual_keycode.into_option();
    if matches!(key, Some(azul::dom::VirtualKeyCode::Escape)) {
        return close_about(&mut data);
    }
    Update::DoNothing
}

/// The window is up: the kit's `--shot` timer.
extern "C" fn on_window_created(mut data: RefAny, mut info: CallbackInfo) -> Update {
    let mut picture = None;
    let mut root = None;
    if let Some(mut s) = data.downcast_mut::<PaintState>() {
        kit::on_window_created(&s.kit, &mut info);
        say_strokes(&s);
        picture = s.picture_to_open.take();
        root = s.kit.clone().downcast_ref::<kit::Kit>().map(|k| k.data_root.clone());
    }
    // The app's life: the drawing is written when the app leaves the foreground, and read back here.
    info.set_lifecycle_handler(data.clone(), on_lifecycle);
    if let (Some(root), None) = (root, picture.as_ref()) {
        kit::spawn_file_jobs(
            &mut info,
            &root,
            vec![FileJob::Get { key: autosave::key() }],
            data.clone(),
            TAG_AUTOSAVE_READ,
            on_files_done,
        );
    }
    if let Some(path) = picture {
        // Read off the UI thread; File > Import's answer decodes it into the background.
        let _request = FilePath::create(path.to_string_lossy().into_owned()).read_bytes(data.clone(), on_import_bytes);
    }
    Update::DoNothing
}

/// The window's title row, drawn by azul (the window is `NoTitle`, so macOS
/// draws only the traffic lights). Flat: the header's colour and no line
/// under it, so the title row and the header read as one bar. Flora: flora's
/// window chrome and its line over the header's leaf (flora draws its own
/// chrome; the bar's colour fields are flat's).
fn title_row(flora: bool) -> Dom {
    if flora {
        return Titlebar::create("AzPaint").dom();
    }
    let mut bar = Titlebar::create("AzPaint")
        .with_background(ColorU::rgb(0x2b, 0x2b, 0x2b))
        .without_border_bottom();
    bar.title_color = ColorU::rgb(0xff, 0xff, 0xff);
    bar.dom()
}

fn extract_point(info: &CallbackInfo) -> Option<(StrokePoint, bool)> {
    let pos_opt = info.get_cursor_relative_to_node().into_option();
    if std::env::var("AZ_PAINT_DEBUG").is_ok() {
        match &pos_opt {
            Some(p) => eprintln!("[paint] cursor_relative_to_node = Some({}, {})", p.x, p.y),
            None => eprintln!("[paint] cursor_relative_to_node = None"),
        }
    }
    let pos = pos_opt?;
    if let Some(pen) = info.get_pen_state().into_option() {
        if pen.in_contact {
            return Some((
                StrokePoint {
                    x: pos.x,
                    y: pos.y,
                    pressure: pen.pressure.max(0.05).min(1.0),
                    tilt_x: pen.tilt.x_tilt,
                    tilt_y: pen.tilt.y_tilt,
                    barrel_roll_rad: pen.barrel_roll_rad,
                },
                pen.is_eraser,
            ));
        }
    }
    Some((
        StrokePoint {
            x: pos.x,
            y: pos.y,
            pressure: 0.5,
            tilt_x: 0.0,
            tilt_y: 0.0,
            barrel_roll_rad: 0.0,
        },
        false,
    ))
}

fn hud_from(info: &CallbackInfo) -> Option<PenHud> {
    info.get_pen_state().into_option().map(|p| PenHud {
        tilt_x_deg: p.tilt.x_tilt.clamp(-90.0, 90.0).round() as i8,
        tilt_y_deg: p.tilt.y_tilt.clamp(-90.0, 90.0).round() as i8,
        twist_deg: p.barrel_roll_rad.to_degrees().round() as i16,
        is_eraser: p.is_eraser,
    })
}

fn update_hud(state: &mut PaintState, hud: Option<PenHud>) -> bool {
    if state.hud == hud {
        false
    } else {
        state.hud = hud;
        true
    }
}

fn tablet_device_line(info: &CallbackInfo) -> Option<String> {
    let devices = info.get_tablet_devices();
    let devices = devices.as_slice();
    let d = devices.iter().max_by_key(|d| d.capabilities.count_ones())?;
    let name = d.name.as_str().trim();
    (!name.is_empty()).then(|| name.to_string())
}

/// The stylus's live values, in the window's language.
fn pen_line(h: PenHud) -> String {
    let degrees = |v: i32| Arg::from(format!("{v:+}"));
    let line = t_args(
        "azpaint-pen",
        &[
            ("x", degrees(i32::from(h.tilt_x_deg))),
            ("y", degrees(i32::from(h.tilt_y_deg))),
            ("twist", degrees(i32::from(h.twist_deg))),
        ],
    );
    if h.is_eraser {
        format!("{line}  \u{b7}  {}", t("azpaint-pen-eraser"))
    } else {
        line
    }
}

fn push_pressure_to_meter(info: &mut CallbackInfo) -> Option<f32> {
    let pct = match info.get_pen_state().into_option() {
        Some(pen) => pen.pressure.clamp(0.0, 1.0) * 100.0,
        None => {
            let ms = info.get_current_mouse_state();
            if ms.left_down {
                50.0
            } else {
                0.0
            }
        }
    };
    let node_id = info.get_node_id_by_marker(ids::PRESSURE).into_option();
    let ok = node_id
        .map(|n| azul::widgets::ProgressBar::update_progress(*info, n, pct))
        .unwrap_or(false);
    if std::env::var("AZ_PAINT_DEBUG").is_ok() {
        eprintln!(
            "[paint] t={}ms fast-path: node={:?} pct={pct} update_progress={ok}",
            dbg_ms(),
            node_id.map(|n| (n.dom.inner, n.node.inner as i64 - 1)),
        );
    }
    ok.then_some(pct)
}

/// Ask for a new frame of the canvas (its `RenderImageCallback`), no relayout.
fn poke_canvas(info: &mut CallbackInfo) {
    if let Some(node) = info.get_node_id_by_marker(ids::CANVAS).into_option() {
        kit::redraw_image(info, node);
    }
}

extern "C" fn on_mouse_down(data: RefAny, info: CallbackInfo) -> Update {
    pointer_down(data, info, pointer::Source::Mouse)
}

extern "C" fn on_touch_down(data: RefAny, info: CallbackInfo) -> Update {
    pointer_down(data, info, pointer::Source::Touch)
}

extern "C" fn on_mouse_move(data: RefAny, info: CallbackInfo) -> Update {
    pointer_move(data, info, pointer::Source::Mouse)
}

extern "C" fn on_touch_move(data: RefAny, info: CallbackInfo) -> Update {
    pointer_move(data, info, pointer::Source::Touch)
}

extern "C" fn on_mouse_up(data: RefAny, info: CallbackInfo) -> Update {
    pointer_up(data, info, pointer::Source::Mouse)
}

extern "C" fn on_touch_up(data: RefAny, info: CallbackInfo) -> Update {
    pointer_up(data, info, pointer::Source::Touch)
}

/// A press of the pointer from `from`: the start of a stroke, unless it is the echo of a gesture the other
/// source owns (a phone's finger raises both).
fn pointer_down(mut data: RefAny, mut info: CallbackInfo, from: pointer::Source) -> Update {
    let mine = data
        .downcast_mut::<PaintState>()
        .is_some_and(|mut s| s.gesture.press(from, pointer::now_ms()));
    if !mine {
        return Update::DoNothing;
    }
    if std::env::var("AZ_PAINT_DEBUG").is_ok() {
        eprintln!("[paint] t={}ms pointer_down {from:?} FIRED", dbg_ms());
    }
    {
        let ms = info.get_current_mouse_state();
        if ms.right_down || ms.middle_down {
            return Update::DoNothing;
        }
    }
    let hud = hud_from(&info);
    let (point, is_eraser) = match extract_point(&info) {
        Some(p) => p,
        None => return Update::DoNothing,
    };
    let mut state = match data.downcast_mut::<PaintState>() {
        Some(s) => s,
        None => return Update::DoNothing,
    };
    update_hud(&mut state, hud);
    state.begin_stroke(point, is_eraser);
    drop(state);
    if let Some(pct) = push_pressure_to_meter(&mut info) {
        if let Some(mut s) = data.downcast_mut::<PaintState>() {
            s.last_pressure = pct;
        }
    }
    poke_canvas(&mut info);
    Update::DoNothing
}

/// A move of the pointer from `from`: a point of the stroke, unless it is the echo of the other source's.
fn pointer_move(mut data: RefAny, mut info: CallbackInfo, from: pointer::Source) -> Update {
    let mine = data
        .downcast_mut::<PaintState>()
        .is_some_and(|mut s| s.gesture.moves(from, pointer::now_ms()));
    if !mine {
        return Update::DoNothing;
    }
    let hud = hud_from(&info);
    let point = extract_point(&info);
    let pushed = push_pressure_to_meter(&mut info);
    let device_line = data
        .downcast_ref::<PaintState>()
        .is_some_and(|s| s.device_line.is_none())
        .then(|| tablet_device_line(&info))
        .flatten();
    let mut state = match data.downcast_mut::<PaintState>() {
        Some(s) => s,
        None => return Update::DoNothing,
    };
    if let Some(pct) = pushed {
        state.last_pressure = pct;
    }
    let mut hud_changed = false;
    if device_line.is_some() {
        state.device_line = device_line;
        hud_changed = true;
    }
    let hud_changed = update_hud(&mut state, hud) || hud_changed;
    if state.current.is_none() {
        return if hud_changed {
            Update::RefreshDom
        } else {
            Update::DoNothing
        };
    }
    match point {
        Some((p, _)) => {
            state.extend_stroke(p);
            drop(state);
            poke_canvas(&mut info);
            Update::DoNothing
        }
        None if hud_changed => Update::RefreshDom,
        None => Update::DoNothing,
    }
}

/// A release of the pointer from `from`: the end of the stroke, unless it is the echo of the other source's.
fn pointer_up(mut data: RefAny, mut info: CallbackInfo, from: pointer::Source) -> Update {
    let mine = data
        .downcast_mut::<PaintState>()
        .is_some_and(|mut s| s.gesture.release(from, pointer::now_ms()));
    if !mine {
        return Update::DoNothing;
    }
    if std::env::var("AZ_PAINT_DEBUG").is_ok() {
        let ms = info.get_current_mouse_state();
        eprintln!(
            "[paint] t={}ms pointer_up {from:?} FIRED (left_down={})",
            dbg_ms(),
            ms.left_down
        );
    }
    let hud = hud_from(&info);
    match data.downcast_mut::<PaintState>() {
        Some(mut s) => {
            update_hud(&mut s, hud);
            s.end_stroke();
            say_strokes(&s);
        }
        None => return Update::DoNothing,
    }
    if let Some(pct) = push_pressure_to_meter(&mut info) {
        if let Some(mut s) = data.downcast_mut::<PaintState>() {
            s.last_pressure = pct;
        }
    }
    let due = data
        .downcast_ref::<PaintState>()
        .is_some_and(|s| s.autosave_due(pointer::now_ms()));
    if due {
        autosave_now(&data, &mut info);
    }
    Update::RefreshDom
}

extern "C" fn on_pointer_gone(mut data: RefAny, _info: CallbackInfo) -> Update {
    if std::env::var("AZ_PAINT_DEBUG").is_ok() {
        eprintln!("[paint] on_pointer_gone FIRED");
    }
    let mut state = match data.downcast_mut::<PaintState>() {
        Some(s) => s,
        None => return Update::DoNothing,
    };
    let had_hud = state.hud.take().is_some();
    let had_stroke = state.current.is_some();
    state.gesture.gone();
    if had_stroke {
        state.end_stroke();
        say_strokes(&state);
    }
    if had_hud || had_stroke {
        Update::RefreshDom
    } else {
        Update::DoNothing
    }
}

/// Edit > Undo (Mod+Z, the item's accelerator).
extern "C" fn on_undo(mut data: RefAny, _info: CallbackInfo) -> Update {
    let Some(mut s) = data.downcast_mut::<PaintState>() else {
        return Update::DoNothing;
    };
    if !s.undo() {
        return Update::DoNothing;
    }
    say_strokes(&s);
    Update::RefreshDom
}

/// Edit > Redo (Mod+Shift+Z).
extern "C" fn on_redo(mut data: RefAny, _info: CallbackInfo) -> Update {
    let Some(mut s) = data.downcast_mut::<PaintState>() else {
        return Update::DoNothing;
    };
    if !s.redo() {
        return Update::DoNothing;
    }
    say_strokes(&s);
    Update::RefreshDom
}

/// Edit > Clear: one undoable step.
extern "C" fn on_clear(mut data: RefAny, _info: CallbackInfo) -> Update {
    let Some(mut s) = data.downcast_mut::<PaintState>() else {
        return Update::DoNothing;
    };
    s.clear_all();
    say_strokes(&s);
    Update::RefreshDom
}

extern "C" fn on_toggle_mode(mut data: RefAny, _info: CallbackInfo) -> Update {
    match data.downcast_mut::<PaintState>() {
        Some(mut s) => s.toggle_metaballs(),
        None => return Update::DoNothing,
    }
    Update::RefreshDom
}

extern "C" fn on_set_metaballs(mut data: RefAny, _info: CallbackInfo) -> Update {
    match data.downcast_mut::<PaintState>() {
        Some(mut s) => s.set_metaballs(true),
        None => return Update::DoNothing,
    }
    Update::RefreshDom
}

extern "C" fn on_set_brush(mut data: RefAny, _info: CallbackInfo) -> Update {
    match data.downcast_mut::<PaintState>() {
        Some(mut s) => s.set_metaballs(false),
        None => return Update::DoNothing,
    }
    Update::RefreshDom
}

extern "C" fn on_import(data: RefAny, _info: CallbackInfo) -> Update {
    let _request = FileDialog::open_file(
        t("azpaint-import-image"),
        OptionString::None,
        OptionFileTypeList::None,
        data,
        on_import_picked,
    );
    Update::DoNothing
}

extern "C" fn on_import_picked(mut data: RefAny, _info: CallbackInfo, result: RefAny) -> Update {
    let path = match azul_appkit::picked::path(result).or_say(|why| azul_appkit::picked::tell::<PaintState>(&mut data, |s| s.notice = Some(why))) {
        Ok(path) => path,
        Err(update) => return update,
    };
    let _request = FilePath::create(path.display().to_string().into()).read_bytes(data, on_import_bytes);
    Update::DoNothing
}

extern "C" fn on_import_bytes(mut data: RefAny, _info: CallbackInfo, result: RefAny) -> Update {
    let Some(read) = FileReadBytesResult::downcast(result).into_option() else {
        return Update::DoNothing;
    };
    let picture = match read.result {
        ResultU8VecFileError::Ok(bytes) => azul_appkit::picture::decode_upright(bytes.as_ref()),
        ResultU8VecFileError::Err(_) => None,
    };
    let Some(mut s) = data.downcast_mut::<PaintState>() else {
        return Update::DoNothing;
    };
    match picture {
        Some((w, h, rgba)) => {
            s.notice = None;
            s.set_background(RawImage::create_rgba8(w, h, rgba, false));
        }
        None => s.notice = Some(t("azpaint-import-failed")),
    }
    Update::RefreshDom
}

/// The tag of the export file jobs.
const TAG_EXPORT: u64 = 1;
/// The drawing written when the app left the foreground, and the one read back at start.
const TAG_AUTOSAVE_WRITE: u64 = 2;
const TAG_AUTOSAVE_READ: u64 = 3;

/// `paint/exports/<stem>-<unix seconds>-<n>.<ext>`: an export's key in the
/// data tree (the counter keeps two exports of one second apart).
fn export_key(stem: &str, ext: &str, n: usize) -> String {
    let secs = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_secs());
    azul_appkit::data::app_key(ABOUT.app_folder, &format!("exports/{stem}-{secs}-{n}.{ext}"))
}

/// Write `bytes` into the data tree under `key` on a Thread (the kit's file
/// job through the Drive - no file write in the callback).
fn write_export(data: &RefAny, info: &mut CallbackInfo, key: String, bytes: Vec<u8>) {
    let mut handle = data.clone();
    let Some(mut s) = handle.downcast_mut::<PaintState>() else {
        return;
    };
    let Some(root) = s.kit.clone().downcast_ref::<kit::Kit>().map(|k| k.data_root.clone()) else {
        return;
    };
    s.export_started(key.clone(), bytes.len());
    drop(s);
    kit::spawn_file_jobs(
        info,
        &root,
        vec![FileJob::Put { key, bytes }],
        data.clone(),
        TAG_EXPORT,
        on_files_done,
    );
}

/// The canvas's size (logical px); `None` while the settings page covers it.
fn canvas_size(info: &mut CallbackInfo) -> Option<(u32, u32)> {
    info.get_node_id_by_marker(ids::CANVAS)
        .into_option()
        .and_then(|node| info.get_node_size(node).into_option())
        .map(|size| (size.width.max(1.0) as u32, size.height.max(1.0) as u32))
}

/// The size an export has: the canvas, and as much more as strokes reach over its edge (drawn in
/// a larger window, or before the phone was turned). A picture is laid out on the canvas alone.
fn export_size(canvas: (u32, u32), strokes: &[Stroke], picture: bool) -> (u32, u32) {
    /// The most px of a side strokes make the export grow to.
    const MAX_SIDE: f32 = 8192.0;
    if picture {
        return canvas;
    }
    let reach = |v: f32| (v + BASE_RADIUS * 2.0).ceil().clamp(1.0, MAX_SIDE) as u32;
    strokes
        .iter()
        .flat_map(|s| &s.points)
        .fold(canvas, |(w, h), p| (w.max(reach(p.x)), h.max(reach(p.y))))
}

/// File > Export PNG (Mod+S): the canvas as it is, into
/// `paint/exports/canvas-*.png` in the data folder.
extern "C" fn on_export(data: RefAny, mut info: CallbackInfo) -> Update {
    export_png(&data, &mut info);
    Update::RefreshDom
}

/// The canvas as a PNG into the data tree (File > Export PNG, the close guard's Save).
fn export_png(data: &RefAny, info: &mut CallbackInfo) {
    let mut data = data.clone();
    let shown = canvas_size(info);
    let (png, n) = {
        let Some(s) = data.downcast_ref::<PaintState>() else {
            return;
        };
        let canvas = shown.or(s.canvas).unwrap_or((1024, 720));
        let (w, h) = export_size(canvas, &s.all_strokes(), s.background.is_some());
        let img = cpu_raster(
            &mut MetaballField::default(),
            &s.all_strokes(),
            s.metaball_mode,
            w,
            h,
            s.background.as_deref(),
        );
        (img.encode_png(), s.exports.len())
    };
    match png {
        ResultU8VecEncodeImageError::Ok(bytes) => {
            write_export(&data, info, export_key("canvas", "png", n), bytes.as_ref().to_vec());
        }
        _ => export_failed(&mut data),
    }
}

/// The drawing could not be encoded: said in the header, and a close waiting for it stays open.
fn export_failed(data: &mut RefAny) {
    if let Some(mut s) = data.downcast_mut::<PaintState>() {
        s.close_after_export = false;
        s.notice = Some(t("azpaint-not-encoded"));
    }
}

/// File > Export SVG (Mod+Shift+S): the strokes as vector shapes, into
/// `paint/exports/strokes-*.svg`.
extern "C" fn on_export_svg(mut data: RefAny, mut info: CallbackInfo) -> Update {
    let shown = canvas_size(&mut info);
    let (svg, n) = match data.downcast_ref::<PaintState>() {
        Some(s) => {
            let canvas = shown.or(s.canvas).unwrap_or((1024, 720));
            let svg = drawing_to_svg(&s.all_strokes(), s.metaball_mode, s.background.as_deref(), canvas);
            (svg, s.exports.len())
        }
        None => return Update::DoNothing,
    };
    match svg {
        Some(svg) => write_export(&data, &mut info, export_key("strokes", "svg", n), svg.into_bytes()),
        None => export_failed(&mut data),
    }
    Update::RefreshDom
}

/// The least time between two autosaves of a drawing in work.
const AUTOSAVE_EVERY_MS: u64 = 5_000;

/// Write the drawing to the autosave (a Thread).
fn autosave_now(data: &RefAny, info: &mut CallbackInfo) {
    let mut handle = data.clone();
    let Some(mut s) = handle.downcast_mut::<PaintState>() else {
        return;
    };
    let Some(root) = s.kit.clone().downcast_ref::<kit::Kit>().map(|k| k.data_root.clone()) else {
        return;
    };
    let bytes = autosave::encode(&s.strokes).into_bytes();
    s.autosaved_edits = s.edits;
    s.autosaved_ms = pointer::now_ms();
    s.autosaving = true;
    drop(s);
    kit::spawn_file_jobs(
        info,
        &root,
        vec![FileJob::Put { key: autosave::key(), bytes }],
        data.clone(),
        TAG_AUTOSAVE_WRITE,
        on_files_done,
    );
}

/// The app's life (`CallbackInfo::set_lifecycle_handler`): a phone ends a background process without another word,
/// so the drawing is written when the app leaves the foreground (and once more when it is about to end), unless
/// nothing changed since the last write.
extern "C" fn on_lifecycle(mut data: RefAny, mut info: CallbackInfo) -> Update {
    let leaving = matches!(
        info.get_lifecycle_event(),
        OptionLifecycleEvent::Some(LifecycleEvent::Paused | LifecycleEvent::WillTerminate)
    );
    if !leaving {
        return Update::DoNothing;
    }
    let handle = data.clone();
    let Some(mut s) = data.downcast_mut::<PaintState>() else {
        return Update::DoNothing;
    };
    // A stroke still being drawn joins the strokes: the finger is gone with the app.
    s.end_stroke();
    if s.edits == s.autosaved_edits {
        return Update::DoNothing;
    }
    drop(s);
    autosave_now(&handle, &mut info);
    Update::DoNothing
}

/// An export was written (or not): `AZPAINT_EXPORTED <key> <bytes>`.
extern "C" fn on_files_done(mut data: RefAny, mut msg: RefAny, mut info: CallbackInfo) -> Update {
    let Some(reply) = kit::take_reply(&mut msg) else {
        return Update::DoNothing;
    };
    let Some(mut s) = data.downcast_mut::<PaintState>() else {
        return Update::DoNothing;
    };
    let mut refresh = false;
    for outcome in reply.outcomes {
        match outcome {
            FileOutcome::Put { key, result } if key == autosave::key() => {
                s.autosaving = false;
                match result {
                    Ok(()) => say(&format!("AZPAINT_AUTOSAVED {} strokes", s.strokes.len())),
                    Err(e) => {
                        // The write did not land: the next stroke or the app leaving the foreground writes again.
                        s.autosaved_edits = s.edits.wrapping_sub(1);
                        eprintln!("[azpaint] {key}: {e}");
                    }
                }
            }
            FileOutcome::Put { key, result } => {
                let size = s.export_answered(&key, result.is_ok()).unwrap_or(0);
                refresh = true;
                match result {
                    Ok(()) => {
                        say(&format!("AZPAINT_EXPORTED {key} {size}"));
                        let root = s.kit.clone().downcast_ref::<kit::Kit>().map(|k| k.data_root.clone());
                        // A close waits for this export: no share sheet over a window that goes.
                        if let (Some(root), false) = (root, s.close_after_export) {
                            let path = azul_appkit::data::local_path(&root, &key).display().to_string();
                            s.notice = Some(share_out(&mut info, &path, &t("azpaint-drawing")));
                        }
                    }
                    Err(e) => {
                        eprintln!("[azpaint] {key}: {e}");
                        s.notice = Some(t_args("azpaint-export-failed", &[("why", Arg::from(e))]));
                    }
                }
            }
            // The drawing of the last run, back on a canvas nobody has drawn on yet.
            FileOutcome::Got { key, result: Ok(Some(bytes)) } if key == autosave::key() => {
                let drawn = !s.strokes.is_empty() || s.current.is_some();
                let strokes = std::str::from_utf8(&bytes).ok().and_then(autosave::decode);
                match strokes {
                    Some(strokes) if !drawn && !strokes.is_empty() => {
                        s.strokes = strokes;
                        s.autosaved_edits = s.edits;
                        s.rev += 1;
                        say(&format!("AZPAINT_RESTORED {} strokes", s.strokes.len()));
                        say_strokes(&s);
                        refresh = true;
                    }
                    Some(_) => {}
                    None => eprintln!("[azpaint] {key}: not a drawing: the canvas starts empty"),
                }
            }
            _ => {}
        }
    }
    if s.close_after_export && s.exports.is_empty() {
        s.close_after_export = false;
        if s.unexported() {
            // The export did not land: the window stays, and the next close asks again.
            eprintln!("[azpaint] the drawing was not exported: the window stays");
            return Update::RefreshDom;
        }
        say("AZPAINT_CLOSED_AFTER_EXPORT");
        info.close_window();
    }
    if refresh {
        Update::RefreshDom
    } else {
        Update::DoNothing
    }
}

/// Starts AzPaint (`--help` for the switches): azlin-appkit's kit (the data
/// root, the remembered theme and mode, `--size`, `--shot`), `--sample`, an
/// image to paint over.
pub fn start() {
    let app_args = match AppArgs::parse(&SPEC, std::env::args().skip(1)) {
        Ok(a) => a,
        Err(message) => {
            println!("{message}");
            std::process::exit(if message.contains("USAGE") { 0 } else { 2 });
        }
    };
    let screen = app_args.screen_or_default(&SPEC).to_string();
    let picture = app_args.files.first().cloned();
    let sample = app_args.sample;
    let kit_ref = kit::create_kit(SPEC, ABOUT, &SHORTCUTS, &[], app_args);
    // The words first: everything from here is said in the language chosen (Settings,
    // `--language`; the system's otherwise).
    let mut config = kit::app_config(&kit_ref);
    let _words = crate::l10n::register(&mut config);
    let mut kit_now = kit_ref.clone();
    let language = kit_now.downcast_ref::<kit::Kit>().map(|k| k.language());
    let _language = language
        .filter(|l| *l != azul_appkit::args::LanguagePref::System)
        .map(|language| azul_appkit::l10n::set_locale(language.tag()));
    if screen == "settings" {
        kit::open_settings(&kit_ref, None);
    }
    let mut state = PaintState::new();
    state.kit = kit_ref.clone();
    state.about_open = screen == "about";
    if sample {
        state.load_sample();
    }
    // A picture named on the command line is read once the window is up: the window shows at
    // once, whatever the picture's size.
    state.picture_to_open = picture;
    let window = kit::window_options(&kit_ref, layout, (1024.0, 720.0), (480.0, 360.0), on_window_created);
    azlin_app_identity::this_app!().create_app(RefAny::new(state), config).run(window);
}

#[cfg(target_os = "android")]
#[ctor::ctor(unsafe)]
fn android_ctor() {
    start();
}

#[cfg(test)]
mod tests {
    use super::*;

    fn stroke(s: &mut PaintState) {
        let p = StrokePoint { x: 10.0, y: 10.0, pressure: 0.5, tilt_x: 0.0, tilt_y: 0.0, barrel_roll_rad: 0.0 };
        s.begin_stroke(p, false);
        s.end_stroke();
    }

    #[test]
    fn a_drawing_is_unexported_until_an_export_of_it_landed() {
        let mut s = PaintState::new();
        assert!(!s.unexported(), "an empty canvas has nothing to lose");
        stroke(&mut s);
        assert!(s.unexported(), "a stroke is new");
        s.export_started(String::from("paint/exports/a.png"), 10);
        assert!(s.unexported(), "the export is on its way, not written");
        assert_eq!(s.export_answered("paint/exports/a.png", true), Some(10));
        assert!(!s.unexported(), "the export holds the drawing as it is");
        assert!(s.undo());
        assert!(s.unexported(), "an undo changes the drawing again");
    }

    #[test]
    fn a_drawing_that_is_not_wanted_is_not_asked_about_again() {
        let mut s = PaintState::new();
        stroke(&mut s);
        s.asking_close = true;
        let written = s.edits;
        s.discard();
        assert!(!s.unexported(), "the guard asks again and the window stays open");
        assert!(s.strokes.is_empty() && !s.asking_close);
        assert_ne!(s.edits, written, "the emptied drawing is a new state for the autosave");
    }

    #[test]
    fn an_export_that_failed_or_holds_an_older_drawing_leaves_it_unexported() {
        let mut s = PaintState::new();
        stroke(&mut s);
        s.export_started(String::from("a.png"), 10);
        stroke(&mut s);
        assert_eq!(s.export_answered("a.png", true), Some(10));
        assert!(s.unexported(), "the second stroke is not in the export");
        s.export_started(String::from("b.png"), 12);
        assert_eq!(s.export_answered("b.png", false), Some(12));
        assert!(s.unexported(), "the export was not written");
    }

    #[test]
    fn flora_and_its_spins_are_flora_and_the_header_keeps_flats_bar() {
        assert!(is_flora("flora"));
        assert!(is_flora("flora:green"));
        assert!(!is_flora("flat"));
        assert!(!is_flora("florabunda"));
        // Flat's dark bar stays; flora's block (after it) lays the leaf and
        // names no colour of its own.
        let (flat, flora) = HEADER.split_once("@theme(flora)").expect("a flora block");
        assert!(flat.contains("background: #2b2b2b;"));
        assert!(flora.contains("background: system:window-background;"));
        assert!(flora.contains("font-family: system:ui;"));
        assert!(!flora.contains('#'), "flora's header names system: colours: {flora}");
    }

    fn pt(x: f32, y: f32, pressure: f32) -> StrokePoint {
        StrokePoint {
            x,
            y,
            pressure,
            tilt_x: 0.0,
            tilt_y: 0.0,
            barrel_roll_rad: 0.0,
        }
    }

    fn row_coverage(img: &RawImage, y: usize, bg: ColorU) -> Vec<u8> {
        let RawImageData::U8(ref px) = img.pixels else {
            panic!("U8 raster")
        };
        let px = px.as_ref();
        (0..img.width)
            .map(|x| {
                let o = (y * img.width + x) * 4;
                let r = px[o] as i32;
                ((bg.r as i32 - r).max(0) * 255 / bg.r.max(1) as i32) as u8
            })
            .collect()
    }

    fn rising_edges(profile: &[u8]) -> usize {
        let inside = |c: u8| c >= 128;
        profile
            .windows(2)
            .filter(|w| !inside(w[0]) && inside(w[1]))
            .count()
    }

    fn black_dab(x: f32, y: f32) -> Stroke {
        Stroke {
            points: vec![pt(x, y, 0.5)],
            color: ColorU {
                r: 0,
                g: 0,
                b: 0,
                a: 255,
            },
            is_eraser: false,
        }
    }

    fn stroke_at(s: &mut PaintState, x: f32) {
        s.begin_stroke(pt(x, x, 0.5), false);
        s.extend_stroke(pt(x + 10.0, x, 0.5));
        s.end_stroke();
    }

    /// Undo / redo through azul_appkit::UndoHistory: a stroke and a Clear are
    /// one step each, Clear can be undone, a new stroke drops the redo branch.
    #[test]
    fn undo_and_redo_walk_strokes_and_clear_through_the_history() {
        let mut s = PaintState::new();
        stroke_at(&mut s, 10.0);
        stroke_at(&mut s, 20.0);
        assert_eq!(s.strokes.len(), 2);
        s.clear_all();
        assert!(s.strokes.is_empty());

        assert!(s.undo(), "the Clear is undone");
        assert_eq!(s.strokes.len(), 2, "both strokes are back");
        assert!(s.undo());
        assert_eq!(s.strokes.len(), 1);
        assert!(s.redo());
        assert_eq!(s.strokes.len(), 2);
        assert_eq!(s.history.redo_label(), Some("Clear"));

        stroke_at(&mut s, 30.0);
        assert_eq!(s.strokes.len(), 3);
        assert!(!s.redo(), "a new stroke drops the redo branch");
        assert!(s.undo() && s.undo() && s.undo());
        assert!(s.strokes.is_empty());
        assert!(!s.undo(), "nothing before the first stroke");
    }

    #[test]
    fn a_press_without_a_stroke_or_a_clear_of_nothing_is_no_step() {
        let mut s = PaintState::new();
        s.end_stroke();
        s.clear_all();
        assert!(!s.history.can_undo());
        stroke_at(&mut s, 5.0);
        let rev = s.rev;
        assert!(s.undo());
        assert!(s.rev > rev, "an undo redraws the canvas");
    }

    #[test]
    fn metaball_merges_have_no_box_edges_and_dabs_keep_their_size() {
        let bg = ColorU {
            r: 250,
            g: 250,
            b: 246,
            a: 255,
        };
        let (w, h) = (100u32, 60u32);
        let alone = metaball_image(
            &mut MetaballField::default(),
            &[black_dab(30.0, 30.0)],
            w,
            h,
            bg,
            None,
        );
        let pair = metaball_image(
            &mut MetaballField::default(),
            &[black_dab(30.0, 30.0), black_dab(60.0, 30.0)],
            w,
            h,
            bg,
            None,
        );

        let alone_row = row_coverage(&alone, 30, bg);
        let pair_row = row_coverage(&pair, 30, bg);
        assert_eq!(rising_edges(&alone_row), 1, "{alone_row:?}");
        assert_eq!(
            rising_edges(&pair_row),
            2,
            "two separate blobs must show exactly two rising edges on the row              \
             through their centres — a notch or spur adds one: {pair_row:?}"
        );
        for y in 0..h as usize {
            let row = row_coverage(&pair, y, bg);
            assert!(
                rising_edges(&row) <= 2,
                "row {y} has a tear/notch (more than one edge per blob): {row:?}"
            );
        }

        let left = |row: &[u8]| (0..30).map(|x| row[x]).collect::<Vec<_>>();
        assert_eq!(
            left(&alone_row),
            left(&pair_row),
            "a neighbour 30 px away changed a dab's rim"
        );

        let first_inside = alone_row.iter().position(|c| *c >= 128).expect("blob");
        let radius = 30.0 - first_inside as f32;
        assert!(
            (7.5..=9.5).contains(&radius),
            "visible radius drifted: {radius}"
        );
    }

    #[test]
    fn the_cpu_canvas_re_rasterises_when_its_box_changes() {
        assert!(cpu_canvas_needs_raster(3, 3, Some((400, 300)), (500, 300)));
        assert!(cpu_canvas_needs_raster(3, 3, None, (500, 300)), "no bitmap yet");
        assert!(cpu_canvas_needs_raster(2, 3, Some((500, 300)), (500, 300)), "strokes changed");
        assert!(!cpu_canvas_needs_raster(3, 3, Some((500, 300)), (500, 300)), "nothing changed");
    }

    #[test]
    fn an_export_key_lives_in_the_apps_exports_folder() {
        let key = export_key("canvas", "png", 2);
        assert!(key.starts_with("paint/exports/canvas-"), "{key}");
        assert!(key.ends_with("-2.png"), "{key}");
    }

    #[test]
    fn the_gpu_metaball_shader_uses_the_cpu_constants() {
        let support_sq = format!("1.0 - q / {:.1}", METABALL_SUPPORT * METABALL_SUPPORT);
        assert!(
            METABALL_FS_BODY.contains(&support_sq),
            "shader support radius: {support_sq}"
        );
        let band = format!(
            "(field - {:.2}) / {:.2}",
            METABALL_ISO - METABALL_AA,
            2.0 * METABALL_AA
        );
        assert!(METABALL_FS_BODY.contains(&band), "shader AA band: {band}");
        assert!(
            METABALL_FS_BODY.contains("t * t * t"),
            "shader must use the cubic Wyvill kernel"
        );
        assert!(
            !METABALL_FS_BODY.contains("1.0 / (q + 0.18)"),
            "the infinite-support kernel is gone"
        );
    }

    #[test]
    fn metaball_kernel_is_compact_and_continuous() {
        assert_eq!(metaball_kernel(0.0), 1.0);
        let s2 = METABALL_SUPPORT * METABALL_SUPPORT;
        assert_eq!(metaball_kernel(s2), 0.0, "exactly zero at the support edge");
        assert_eq!(metaball_kernel(s2 * 4.0), 0.0, "and beyond it");
        assert_eq!(metaball_kernel(f32::NAN), 0.0);
        let mut prev = 1.0f32;
        for i in 1..=400 {
            let q = s2 * (i as f32 / 400.0);
            let c = metaball_kernel(q);
            assert!(c <= prev && c >= 0.0, "q={q}: {c} > {prev}");
            assert!(prev - c < 0.02, "jump at q={q}: {prev} → {c}");
            prev = c;
        }
        assert!(prev < 1e-6, "the last sample before the edge is ~0: {prev}");
    }

    #[test]
    fn svg_export_brush_strokes_as_lines() {
        let strokes = vec![Stroke {
            points: vec![pt(10.0, 20.0, 0.5), pt(40.0, 60.0, 1.0)],
            color: ColorU {
                r: 200,
                g: 30,
                b: 40,
                a: 255,
            },
            is_eraser: false,
        }];
        let svg = strokes_to_svg(&strokes, false);
        assert!(svg.starts_with("<svg"), "{svg}");
        assert!(svg.ends_with("</svg>"), "{svg}");
        assert!(
            svg.contains("<line"),
            "brush stroke must serialize as line segments: {svg}"
        );
        assert!(
            svg.contains("rgb(200,30,40)"),
            "stroke colour must survive: {svg}"
        );
        assert!(svg.contains("stroke-linecap=\"round\""), "{svg}");
        assert!(svg.contains("viewBox=\""), "{svg}");
    }

    #[test]
    fn svg_export_metaball_strokes_as_ellipses_and_eraser_uses_bg() {
        let strokes = vec![Stroke {
            points: vec![pt(5.0, 5.0, 0.8)],
            color: ColorU {
                r: 1,
                g: 2,
                b: 3,
                a: 255,
            },
            is_eraser: true,
        }];
        let svg = strokes_to_svg(&strokes, true);
        let bg = canvas_bg();
        assert!(
            svg.contains("<ellipse"),
            "metaball stroke must serialize as ellipses: {svg}"
        );
        assert!(
            svg.contains(&format!("rgb({},{},{})", bg.r, bg.g, bg.b)),
            "eraser must use the canvas background colour: {svg}"
        );
        assert!(
            !svg.contains("rgb(1,2,3)"),
            "eraser must NOT use the stroke colour: {svg}"
        );
    }

    #[test]
    fn svg_export_empty_model_is_valid() {
        let svg = strokes_to_svg(&[], true);
        assert!(svg.starts_with("<svg") && svg.ends_with("</svg>"), "{svg}");
        assert!(!svg.contains("inf") && !svg.contains("NaN"), "{svg}");
    }
}
