//! AzPdf - a PDF viewer on the public azul API.
//!
//! azul parses the PDF once (`ParsedPdf`, printpdf underneath) and hands
//! each page over as SVG; a page in the view is that SVG read into a DOM (on
//! a Thread, `jobs`) - its text real text in the page's own fonts - and a
//! thumbnail a picture azul's SVG renderer draws. The window is the document
//! shell: the thumbnails and the outline in the navigation pane, the toolbar
//! and the pages in the document (a vertical VirtualView: only the pages in
//! view exist), the search hits in the side pane, the status bar under it. azlin-appkit gives the switches
//! (`AzPdf [FILE.pdf]`, `--theme`, `--mode`, `--size`, `--shot`,
//! `--sample`, `--data-dir`), the settings page (Mod+,) and About.
//!
//! Data: a PDF stays where it is; the data tree holds the recent documents
//! (`pdf/recent.json`, with the page each was left at) and, with `--sample`,
//! the sample document (`pdf/samples/AzPdf sample.pdf`), written through
//! azlin-storage's drive on a Thread.
//!
//! A start with no argument opens the window when nobody is at a terminal and prints the short help when somebody is; `AzPdf gui
//! [FILE.pdf]` always opens the window (`start`, the rule of azlin-start-mode). Any other first argument goes the way it always
//! went: the export switches below, or the window with the switches and the file.
//!
//! Without a window: `AzPdf --export-png OUT.png [--page N] [--width W]
//! FILE.pdf` draws one page through the viewer's own render path,
//! `--export-svg OUT.svg` writes the page's SVG (the Chrome probe,
//! `scripts/pdf_chrome_probe.py`).
//!
//! stdout, for scripts (`scripts/azpdf_e2e.py`): `AZPDF_OPENED <pages> <path>`,
//! `AZPDF_OPEN_ERROR <why>`, `AZPDF_RENDERED <page> dom` (a page's DOM made,
//! 1-based), `AZPDF_PAGE <n>` when the current page changes,
//! `AZPDF_ZOOM <percent>`, `AZPDF_LAID_OUT <percent>` when the page view lays
//! its pages out at a new scale (`scripts/azpdf_resize_e2e.py` counts them
//! during a window drag), `AZPDF_HITS <n>`, `AZPDF_RECENT_SAVED`,
//! `AZPDF_FORM <fields>` when a document with a form opens, `AZPDF_FIELD
//! <name>=<value>` when the user changes a field, `AZPDF_FILLED <bytes>` when a
//! filled copy is saved.
//!
//! A PDF with a form shows an input over each field (a text box, a check
//! box, a drop-down); "Export filled PDF" saves a flattened copy with the
//! values (`ParsedPdf::fill_form`). Without a window: `AzPdf --export-filled
//! OUT.pdf [--set NAME=VALUE]... FILE.pdf`.

use std::{
    ops::Range,
    path::{Path, PathBuf},
    time::Instant as StdInstant,
};

use azul::{
    dialog::{FileDialog, FileOpenResult},
    dom::{DomId, NodeId, VirtualKeyCode},
    file::FileTypeList,
    image::ImageRef,
    option::OptionFileTypeList,
    prelude::*,
    str::String as AzString,
    time::SystemTimeDiff,
    vec::StringVec,
    error::KeyringResult,
    pdf::PdfStamp,
    svg::{CssPath, CssPathSelector, PdfRect},
    widgets::{CloseGuardEvent, CloseGuardEventKind, DialogState, ModalState, StandardDialogEvent, StandardDialogEventKind},
};
use azul_appkit::{
    about::AboutInfo,
    args::{AppArgs, AppSpec, LanguagePref},
    data::{app_key, local_path},
    files::{FileJob, FileOutcome},
    find::TextMatch,
    l10n::{t, t_args, Arg},
    share,
    shortcuts::Shortcut,
    ui as kit,
};

pub mod ids;
pub mod jobs;
mod l10n;
#[cfg(test)]
mod l10n_tests;
pub mod model;
pub mod signature;
pub mod start;
#[cfg(test)]
#[path = "signature_tests.rs"]
mod signature_tests;
#[cfg(test)]
#[path = "sample_text_tests.rs"]
mod sample_text_tests;
pub mod ui;

#[cfg(test)]
mod model_tests;

use jobs::{Doc, Done, Job, JobInit, Kind, Outcome};
use model::{
    filled_name, picture_width, plan_renders, render_width, search, ExportFormat, ExportRequest,
    FormValues, Hit, PageCache, Recent, RecentDoc, Strip, ViewMemo, ViewSize, Zoom,
};

/// What azlin-appkit's switches know about AzPdf.
pub const SPEC: AppSpec = AppSpec {
    name: "AzPdf",
    binary: "AzPdf",
    summary: "a PDF viewer",
    screens: &["viewer"],
    files_help: "the PDF to open",
};

/// The About facts.
pub const ABOUT: AboutInfo = AboutInfo {
    name: "AzPdf",
    version: env!("CARGO_PKG_VERSION"),
    summary: "A PDF viewer: page thumbnails, the outline, zoom and search. azul reads the PDF \
              and draws every page through its SVG renderer. The recent documents are kept in \
              your data folder.",
    license: "MIT",
    app_folder: "pdf",
};

/// The keys AzPdf answers (the kit adds Mod+, / F1 / Escape): the groups and what the keys do
/// are keys of AzPdf's words.
pub const SHORTCUTS: [Shortcut; 10] = [
    Shortcut::new("azpdf-document", "Mod+O", "azpdf-open-pdf"),
    Shortcut::new("azpdf-shortcuts-view", "Mod+=", "azpdf-zoom-in"),
    Shortcut::new("azpdf-shortcuts-view", "Mod+-", "azpdf-zoom-out"),
    Shortcut::new(
        "azpdf-shortcuts-view",
        "Mod+0",
        "azpdf-shortcut-actual-size",
    ),
    Shortcut::new(
        "azpdf-pages",
        "Page Down / Page Up",
        "azpdf-shortcut-next-previous",
    ),
    Shortcut::new(
        "azpdf-pages",
        "Mod+Home / Mod+End",
        "azpdf-shortcut-first-last",
    ),
    Shortcut::new("azpdf-document", "Mod+S", "azpdf-shortcut-save-copy"),
    Shortcut::new("azpdf-shortcuts-search", "Mod+F", "azpdf-shortcut-find"),
    Shortcut::new("azpdf-shortcuts-search", "Enter / F3", "azpdf-shortcut-next-hit"),
    Shortcut::new("azpdf-shortcuts-search", "Shift+Enter / Shift+F3", "azpdf-shortcut-previous-hit"),
];

/// The recent documents' file in the app's folder.
pub const RECENT_FILE: &str = "recent.json";
/// The sample document's key in the app's folder.
pub const SAMPLE_FILE: &str = "samples/AzPdf sample.pdf";

/// How many render threads run at once, and pages per thread.
const MAX_RENDER_THREADS: usize = 2;
const RENDER_BATCH: usize = 2;
/// Pages kept: the view's DOMs, and the thumbnails' pictures.
const PAGE_CACHE: usize = 10;
/// How many page pictures (`AppState::pictures`) are kept: the pages in
/// view and one either side, at the scale they are laid out at.
const PICTURE_CACHE: usize = 4;
const THUMB_CACHE: usize = 160;
/// The thumbnails' width, CSS px.
pub const THUMB_W: f32 = 112.0;
/// The "width" a page DOM is cached and planned at: a DOM has every size.
pub const PAGE_DOM: u32 = 0;
/// The pump: plans renders, scrolls, saves the recent list.
const PUMP_MS: u64 = 120;
/// The recent list is saved at most this often while pages turn.
const RECENT_SAVE_MS: u128 = 2_000;

/// The write-back tags of the kit's file jobs.
const TAG_RECENT_LOAD: u64 = 1;
const TAG_RECENT_SAVE: u64 = 2;
const TAG_SAMPLE_SAVE: u64 = 3;

/// The navigation pane's tab.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Nav {
    Pages,
    Outline,
}

/// The search: the query, the pages' text (read once per document), the hits.
#[derive(Default)]
pub struct SearchState {
    pub query: String,
    pub texts: Option<Vec<String>>,
    pub running: bool,
    /// A search ran (the side pane shows its hits, none included).
    pub ran: bool,
    pub hits: Vec<Hit>,
    /// The hit shown last (Enter and F3 go on from it).
    pub at: Option<usize>,
}

pub struct AppState {
    pub kit: RefAny,
    pub data_root: PathBuf,
    pub doc: Option<Doc>,
    /// The path being opened (the parse runs).
    pub loading: Option<String>,
    /// Why the last open failed.
    pub error: Option<String>,
    /// Bumped per open: answers about an older document are dropped.
    pub generation: u64,
    /// The generation the page view last laid out (a scroll waits for it).
    pub view_generation: u64,
    pub zoom: Zoom,
    /// The page view's size in CSS px, and the size the pages are laid out
    /// at while the window is resized (the page view sets it, the pump
    /// settles it).
    pub view: ViewSize,
    /// The scale the page view last laid its pages out at: a new one prints
    /// `AZPDF_LAID_OUT`. `None` until a document's first layout.
    pub laid_out_scale: Option<f32>,
    /// What the page view's DOM was last built from - the pages in it, the
    /// view's width, the shown and the laid-out scale (the bits of each
    /// `f32`), whether the window was being resized (the pages show their
    /// pictures then), the signatures (their revision, and one waiting to be
    /// placed: the pages take clicks then): a call with the same keeps the DOM.
    pub pages_built: ViewMemo<(usize, usize, u32, u32, u32, bool, u64)>,
    /// Whether the page view's DOM shows a page's picture instead of its
    /// DOM (`model::page_face`, a window drag): once the view settles it is
    /// made again with the pages' DOMs, whatever the scale.
    pub pictures_shown: bool,
    /// What the thumbnail rail's DOM was last built from - the thumbnails in
    /// it, the rail's width, the current page.
    pub thumbs_built: ViewMemo<(usize, usize, u32, usize)>,
    /// The display's density (physical px per CSS px).
    pub dpi: f32,
    pub current_page: usize,
    /// The page the window shows as current (refresh when it changes).
    pub shown_page: usize,
    pub visible: Range<usize>,
    pub thumbs_visible: Range<usize>,
    /// The pages' DOMs, by page (width [`PAGE_DOM`]).
    pub pages: PageCache<Dom>,
    pub thumbs: PageCache<ImageRef>,
    /// The pages as pictures at the scale their DOMs are laid out at, by
    /// (page, width): a window drag shows these scaled onto the page frames
    /// instead of the DOMs, which the page view would lay out again at every
    /// step of the drag ([`model::page_face`]).
    pub pictures: PageCache<ImageRef>,
    /// Renders in flight: (kind, page, width).
    pub running: Vec<(Kind, usize, u32)>,
    pub render_threads: usize,
    pub nav: Nav,
    pub recent: Recent,
    pub recent_dirty: bool,
    /// The list of the last run was read: before that a save would leave only the document that is open.
    pub recent_loaded: bool,
    pub saving_recent: bool,
    pub last_recent_save: StdInstant,
    pub search: SearchState,
    /// The form's values as the user has them.
    pub form: FormValues,
    /// The window's close was held: the "Save changes?" question shows.
    pub asking_close: bool,
    /// "Save" on that question: the window closes once the filled copy is saved.
    pub close_after_fill: bool,
    /// The PDF to open next: the open one holds values or signatures no saved copy has, and the question about them shows
    /// (`asking_open`) or its copy is being saved.
    pub open_after: Option<String>,
    pub asking_open: bool,
    /// Scroll to this page once the view has laid out (after an open or a
    /// zoom change).
    pub pending_scroll: Option<usize>,
    pub status: String,
    /// The toolbar's measured fit (its Resize events).
    pub toolbar_fit: azul_appkit::pieces::ToolbarFit,
    pub pump: TimerId,
    /// From the command line: a PDF to open, the sample to make.
    pub open_on_start: Option<String>,
    pub sample: bool,
    /// The signature pad, while it is open (Sign).
    pub pad: Option<signature::Pad>,
    /// The signature kept in the keyring (read when the pad first opens): its SVG.
    pub saved_signature: Option<String>,
    /// The keyring was asked for the saved signature (once a run).
    pub signature_asked: bool,
    /// What the keyring request on the way is for.
    pub keyring_waiting: Option<SignatureKeyring>,
    /// A signature to place: the next click on a page puts it there.
    pub placing: Option<String>,
    /// The signatures placed on the document's pages, with their drawings.
    pub signatures: Vec<(signature::PlacedSignature, String)>,
    /// Counts up with every signature placed or removed; the one the last saved copy holds.
    pub signature_revision: u64,
    pub signatures_kept: u64,
}

/// A keyring request about the signature.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SignatureKeyring {
    Read,
    Keep,
}

/// The keyring item AzPdf keeps the user's signature under (its SVG).
pub const SIGNATURE_KEY: &str = "azpdf.signature";

impl AppState {
    fn new(kit: RefAny, data_root: PathBuf, open_on_start: Option<String>, sample: bool) -> Self {
        AppState {
            kit,
            data_root,
            doc: None,
            loading: None,
            error: None,
            generation: 0,
            view_generation: 0,
            zoom: Zoom::FitWidth,
            view: ViewSize::new((900.0, 700.0)),
            laid_out_scale: None,
            pages_built: ViewMemo::new(),
            pictures_shown: false,
            thumbs_built: ViewMemo::new(),
            dpi: 1.0,
            current_page: 0,
            shown_page: 0,
            visible: 0..0,
            thumbs_visible: 0..0,
            pages: PageCache::new(PAGE_CACHE),
            thumbs: PageCache::new(THUMB_CACHE),
            pictures: PageCache::new(PICTURE_CACHE),
            running: Vec::new(),
            render_threads: 0,
            nav: Nav::Pages,
            recent: Recent::default(),
            recent_dirty: false,
            recent_loaded: false,
            saving_recent: false,
            last_recent_save: StdInstant::now(),
            search: SearchState::default(),
            form: FormValues::default(),
            asking_close: false,
            close_after_fill: false,
            open_after: None,
            asking_open: false,
            pending_scroll: None,
            status: String::new(),
            toolbar_fit: azul_appkit::pieces::ToolbarFit::default(),
            pump: TimerId::unique(),
            open_on_start,
            sample,
            pad: None,
            saved_signature: None,
            signature_asked: false,
            keyring_waiting: None,
            placing: None,
            signatures: Vec::new(),
            signature_revision: 0,
            signatures_kept: 0,
        }
    }

    /// Whether the document holds what no saved copy does: values typed into its form, or
    /// signatures placed on it.
    #[must_use]
    pub fn unsaved(&self) -> bool {
        self.form.unsaved() || self.signature_revision != self.signatures_kept
    }

    /// "Don't Save": what was typed and placed counts as kept, so that nothing asks about it again.
    pub fn let_go(&mut self) {
        let values = self.form.all();
        self.form.keep(&values);
        self.signatures_kept = self.signature_revision;
    }

    /// The recent list of the last run arrived. A document that was opened before it starts at the page it was left at, unless pages were
    /// turned since. The document stays first in the list.
    pub fn take_recent(&mut self, mut loaded: Recent) {
        self.recent_loaded = true;
        let left_at = self.doc.as_ref().and_then(|d| loaded.get(&d.path).map(|r| r.last_page.min(d.page_count().saturating_sub(1))));
        if let (Some(page), 0) = (left_at, self.current_page) {
            self.current_page = page;
            self.shown_page = page;
            self.visible = page..page + 1;
            self.pending_scroll = Some(page);
        }
        if let Some(entry) = self.recent_entry() {
            loaded.touch(entry);
            self.recent_dirty = true;
        }
        self.recent = loaded;
    }

    /// The placed signatures as the engine draws them into a copy.
    #[must_use]
    pub fn stamps(&self) -> Vec<PdfStamp> {
        self.signatures
            .iter()
            .map(|(placed, svg)| {
                let r = placed.rect;
                PdfStamp::create(
                    placed.page,
                    PdfRect {
                        x: r.x,
                        y: r.y,
                        width: r.width,
                        height: r.height,
                    },
                    AzString::from(svg.as_str()),
                )
            })
            .collect()
    }

    /// The scale the pages are shown at.
    #[must_use]
    pub fn scale(&self) -> f32 {
        self.scale_in(self.view.live())
    }

    /// The scale the pages' DOMs are laid out at: the shown one, except
    /// while the window is resized ([`ViewSize`]).
    #[must_use]
    pub fn layout_scale(&self) -> f32 {
        self.scale_in(self.view.settled())
    }

    /// The zoom's scale in a page view of `view` CSS px.
    fn scale_in(&self, view: (f32, f32)) -> f32 {
        let sizes = self.doc.as_ref().map_or(&[][..], |d| d.sizes.as_slice());
        self.zoom.scale(view.0, view.1, sizes)
    }

    /// The strip of pages at the current scale.
    #[must_use]
    pub fn strip(&self) -> Strip {
        let sizes = self.doc.as_ref().map_or(&[][..], |d| d.sizes.as_slice());
        Strip::new(sizes, self.scale())
    }

    /// The thumbnails' scale: the widest page is [`THUMB_W`] wide.
    #[must_use]
    pub fn thumb_scale(&self) -> f32 {
        let widest = self.doc.as_ref().map_or(0.0, |d| {
            d.sizes.iter().map(|p| p.css(1.0).0).fold(0.0_f32, f32::max)
        });
        if widest > 0.0 {
            THUMB_W / widest
        } else {
            1.0
        }
    }

    /// The width page `page` is rendered at in the thumbnail rail.
    #[must_use]
    pub fn thumb_render_width(&self, page: usize) -> u32 {
        let scale = self.thumb_scale();
        let css = self
            .doc
            .as_ref()
            .and_then(|d| d.sizes.get(page))
            .map_or(0.0, |p| p.css(scale).0);
        render_width(css, self.dpi)
    }

    /// The width page `page`'s picture is drawn at
    /// ([`model::picture_width`], at the scale the pages are laid out at).
    #[must_use]
    pub fn picture_width_of(&self, page: usize) -> u32 {
        self.doc
            .as_ref()
            .and_then(|d| d.sizes.get(page))
            .map_or(0, |size| picture_width(*size, self.layout_scale()))
    }

    fn running_of(&self, kind: Kind) -> Vec<(usize, u32)> {
        self.running
            .iter()
            .filter(|(k, _, _)| *k == kind)
            .map(|(_, p, w)| (*p, *w))
            .collect()
    }

    /// The next pages to render: the pages in view, one either side, then
    /// the thumbnails in view - minus what is drawn or being drawn.
    fn next_batch(&self) -> Vec<(Kind, usize, u32)> {
        let Some(doc) = self.doc.as_ref() else {
            return Vec::new();
        };
        let n = doc.page_count();
        if n == 0 {
            return Vec::new();
        }
        let mut wanted: Vec<usize> = self.visible.clone().filter(|p| *p < n).collect();
        if wanted.is_empty() {
            wanted.push(self.current_page.min(n - 1));
        }
        let first = wanted[0];
        let last = wanted[wanted.len() - 1];
        if first > 0 {
            wanted.push(first - 1);
        }
        if last + 1 < n {
            wanted.push(last + 1);
        }
        let mut out = Vec::new();
        let running = self.running_of(Kind::Page);
        for page in wanted {
            let planned =
                plan_renders(&[page], PAGE_DOM, |p| self.pages.has(p, PAGE_DOM), &running, 1);
            out.extend(planned.into_iter().map(|(p, w)| (Kind::Page, p, w)));
            if out.len() >= RENDER_BATCH {
                return out;
            }
        }
        if self.nav == Nav::Pages {
            let running = self.running_of(Kind::Thumb);
            for page in self.thumbs_visible.clone().filter(|p| *p < n) {
                let width = self.thumb_render_width(page);
                let planned =
                    plan_renders(&[page], width, |p| self.thumbs.has(p, width), &running, 1);
                out.extend(planned.into_iter().map(|(p, w)| (Kind::Thumb, p, w)));
                if out.len() >= RENDER_BATCH {
                    return out;
                }
            }
        }
        // The pages in view as pictures at the scale they are laid out at,
        // for the next window drag. Last: they never hold up a page or a
        // thumbnail.
        let running = self.running_of(Kind::Picture);
        for page in self.visible.clone().filter(|p| *p < n) {
            let width = self.picture_width_of(page);
            let planned =
                plan_renders(&[page], width, |p| self.pictures.has(p, width), &running, 1);
            out.extend(planned.into_iter().map(|(p, w)| (Kind::Picture, p, w)));
            if out.len() >= RENDER_BATCH {
                return out;
            }
        }
        out
    }

    /// The render threads to start now (at most [`MAX_RENDER_THREADS`] run).
    fn plan_jobs(&mut self) -> Vec<Job> {
        let mut jobs = Vec::new();
        while self.render_threads < MAX_RENDER_THREADS {
            let Some(pdf) = self.doc.as_ref().map(|d| d.pdf.clone()) else {
                break;
            };
            let batch = self.next_batch();
            if batch.is_empty() {
                break;
            }
            self.running.extend(batch.iter().copied());
            self.render_threads += 1;
            jobs.push(Job::Render {
                generation: self.generation,
                pdf,
                pages: batch,
            });
        }
        jobs
    }

    /// The recent entry of the open document, at its current page.
    fn recent_entry(&self) -> Option<RecentDoc> {
        let doc = self.doc.as_ref()?;
        Some(RecentDoc {
            path: doc.path.clone(),
            title: doc.title.clone(),
            pages: doc.page_count(),
            last_page: self.current_page,
            opened: std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map_or(0, |d| d.as_secs()),
        })
    }

    /// Runs the search over the pages' texts it has.
    fn run_search(&mut self) {
        let texts = self.search.texts.as_deref().unwrap_or(&[]);
        self.search.hits = search(texts, self.search.query.trim(), TextMatch::default());
        self.search.ran = true;
        self.search.running = false;
        self.search.at = None;
        println!("AZPDF_HITS {}", self.search.hits.len());
        self.status = match self.search.hits.len() {
            0 => t_args(
                "azpdf-no-matches-for",
                &[("query", Arg::from(self.search.query.trim()))],
            ),
            n => t_args("azpdf-matches", &[("count", Arg::from(n))]),
        };
    }
}

// ==== Start ====

pub fn run() {
    let argv: Vec<String> = std::env::args().skip(1).collect();
    let window_args = match start::start_here(&argv) {
        start::Action::Export(request) => {
            let code = match request.and_then(|r| export(&r)) {
                Ok(done) => {
                    println!("{done}");
                    0
                }
                Err(why) => {
                    eprintln!("AzPdf: {why}");
                    2
                }
            };
            std::process::exit(code);
        }
        start::Action::Help { reason } => {
            azlin_start_mode::print_help(&start::help_text(reason));
            std::process::exit(azlin_start_mode::EXIT_HELP);
        }
        start::Action::NoWindow => {
            eprintln!("{}", azlin_start_mode::NO_DISPLAY);
            std::process::exit(azlin_start_mode::EXIT_NO_DISPLAY);
        }
        start::Action::Window(window_args) => window_args,
    };
    let args = match AppArgs::parse(&SPEC, window_args) {
        Ok(a) => a,
        Err(why) => {
            eprintln!("{why}");
            std::process::exit(2);
        }
    };
    let open_on_start = args.files.first().map(|p| p.display().to_string());
    let sample = args.sample;
    let kit_ref = kit::create_kit(SPEC, ABOUT, &SHORTCUTS, &[], args);
    // The words first: everything from here is said in the language chosen (Settings,
    // `--language`; the system's otherwise).
    let mut config = kit::app_config(&kit_ref);
    let _words = l10n::register(&mut config);
    let mut kit_now = kit_ref.clone();
    let language = kit_now.downcast_ref::<kit::Kit>().map(|k| k.language());
    let _language = language
        .filter(|l| *l != LanguagePref::System)
        .map(|language| azul_appkit::l10n::set_locale(language.tag()));
    let data_root = {
        let mut k = kit_ref.clone();
        k.downcast_ref::<kit::Kit>()
            .map(|k| k.data_root.clone())
            .unwrap_or_default()
    };
    let state = AppState::new(kit_ref.clone(), data_root, open_on_start, sample);
    let app = azlin_app_identity::this_app!().create_app(RefAny::new(state), config);
    let window = kit::window_options(
        &kit_ref,
        ui::layout,
        (1280.0, 860.0),
        (720.0, 480.0),
        on_window_created,
    );
    app.run(window);
}

/// `--export-png` / `--export-svg`: one page written without a window,
/// through the viewer's own path.
fn export(request: &ExportRequest) -> Result<String, String> {
    let doc = jobs::open(&request.file).map_err(|why| why.in_english(&model::file_title(&request.file)))?;
    if request.page >= doc.page_count() {
        return Err(format!(
            "{} has {} pages, there is no page {}",
            request.file,
            doc.page_count(),
            request.page + 1
        ));
    }
    let bytes = match request.format {
        ExportFormat::Filled => jobs::fill_pdf(&doc.pdf, &request.values, Vec::new(), true)
            .map_err(|why| format!("the form could not be filled: {why}"))?,
        ExportFormat::Svg => jobs::page_svg(&doc.pdf, request.page)
            .ok_or_else(|| "the page has no SVG".to_string())?
            .into_bytes(),
        ExportFormat::Png => {
            let raw = jobs::render_page_raw(&doc.pdf, request.page, request.width)
                .ok_or_else(|| "the page could not be drawn".to_string())?;
            match raw.encode_png().into_result() {
                Ok(png) => png.as_ref().to_vec(),
                Err(_) => return Err("the page could not be encoded as PNG".to_string()),
            }
        }
    };
    std::fs::write(&request.out, &bytes)
        .map_err(|e| format!("{} could not be written: {e}", request.out))?;
    Ok(format!(
        "AZPDF_EXPORTED {} {} {}",
        request.page + 1,
        doc.page_count(),
        request.out
    ))
}

/// The kit's handle, out of the app's state.
fn kit_of(data: &mut RefAny) -> Option<RefAny> {
    data.downcast_ref::<AppState>().map(|s| s.kit.clone())
}

/// The window exists: the kit's `--shot` timer, the recent list, the pump,
/// then the document from the command line (or the sample).
extern "C" fn on_window_created(mut data: RefAny, mut info: CallbackInfo) -> Update {
    if let Some(kit_ref) = kit_of(&mut data) {
        kit::on_window_created(&kit_ref, &mut info);
    }
    let handle = data.clone();
    let Some(mut s) = data.downcast_mut::<AppState>() else {
        return Update::DoNothing;
    };
    kit::spawn_file_jobs(
        &mut info,
        &s.data_root,
        vec![FileJob::Get {
            key: app_key(ABOUT.app_folder, RECENT_FILE),
        }],
        handle.clone(),
        TAG_RECENT_LOAD,
        on_file_done,
    );
    let pump = Timer::create(handle.clone(), on_pump, info.get_system_time_fn())
        .with_interval(Duration::System(SystemTimeDiff::from_millis(PUMP_MS)));
    info.add_timer(s.pump, pump);
    // What the system hands to the app ("Open with", a double click while the window is open).
    info.set_open_handler(handle.clone(), on_open_request);
    if let Some(path) = s.open_on_start.take() {
        open_or_ask(&mut info, &handle, &mut s, path);
    } else if s.sample {
        s.status = t("azpdf-making-sample");
        spawn(&mut info, &handle, Job::Sample);
    }
    Update::RefreshDom
}

/// Starts `job` on an azul Thread; its answer comes to [`on_job_done`].
fn spawn(info: &mut CallbackInfo, app: &RefAny, job: Job) {
    info.add_thread(
        ThreadId::unique(),
        Thread::create(
            RefAny::new(JobInit { job: Some(job) }),
            app.clone(),
            jobs::job_thread,
        ),
    );
}

/// What the system hands to the app: the first PDF of the request opens; one that did not arrive says why.
extern "C" fn on_open_request(mut data: RefAny, mut info: CallbackInfo) -> Update {
    let Some(request) = info.get_open_request().into_option() else {
        return Update::DoNothing;
    };
    let arrived = share::arrived_files(&request);
    let handle = data.clone();
    let Some(mut s) = data.downcast_mut::<AppState>() else {
        return Update::DoNothing;
    };
    for file in arrived {
        match file {
            share::Arrived::File { path, .. } => {
                open_or_ask(&mut info, &handle, &mut s, path.display().to_string());
                return Update::RefreshDom;
            }
            share::Arrived::Failed { sentence } => s.status = sentence,
        }
    }
    Update::RefreshDom
}

/// Opens the PDF at `path`, unless the open one holds what no saved copy does: then the person is asked first ([`on_open_answer`]).
fn open_or_ask(info: &mut CallbackInfo, app: &RefAny, s: &mut AppState, path: String) {
    if s.unsaved() {
        s.open_after = Some(path);
        s.asking_open = true;
    } else {
        start_open(info, app, s, path);
    }
}

/// The question before another PDF takes the place of one with unsaved values: Save makes the copy and opens the other one once it is
/// saved, Don't Save opens it now, Cancel stays.
pub extern "C" fn on_open_answer(mut data: RefAny, mut info: CallbackInfo, event: StandardDialogEvent) -> Update {
    let handle = data.clone();
    let Some(mut s) = data.downcast_mut::<AppState>() else {
        return Update::DoNothing;
    };
    s.asking_open = false;
    match (event.kind, event.index) {
        (StandardDialogEventKind::Button, 0) => {
            if !export_filled(&mut s, &mut info, &handle) {
                s.open_after = None;
            }
        }
        (StandardDialogEventKind::Button, 1) => {
            s.let_go();
            if let Some(path) = s.open_after.take() {
                start_open(&mut info, &handle, &mut s, path);
            }
        }
        _ => s.open_after = None,
    }
    Update::RefreshDom
}

/// The question was closed (Escape, its close button): Cancel.
pub extern "C" fn on_open_question_closed(mut data: RefAny, _info: CallbackInfo, _state: ModalState) -> Update {
    if let Some(mut s) = data.downcast_mut::<AppState>() {
        s.asking_open = false;
        s.open_after = None;
    }
    Update::RefreshDom
}

/// The biggest PDF AzPdf reads: a scanned book has a few hundred megabytes.
const OPEN_CAP_BYTES: u64 = 512 << 20;

/// Opens the PDF at `path` (read and parsed on a Thread).
pub(crate) fn start_open(info: &mut CallbackInfo, app: &RefAny, s: &mut AppState, path: String) {
    if let Some(sentence) = share::open_refusal_at(Path::new(&path), OPEN_CAP_BYTES) {
        s.status.clone_from(&sentence);
        s.error = Some(sentence);
        return;
    }
    s.generation += 1;
    s.loading = Some(path.clone());
    s.error = None;
    s.running.clear();
    s.status = t_args(
        "azpdf-opening",
        &[("title", Arg::from(model::file_title(&path)))],
    );
    spawn(
        info,
        app,
        Job::Open {
            generation: s.generation,
            path,
        },
    );
}

/// The document `doc` is open: the view starts at the page it was left at.
fn show(s: &mut AppState, doc: Doc) {
    let last = s
        .recent
        .get(&doc.path)
        .map_or(0, |r| r.last_page)
        .min(doc.page_count().saturating_sub(1));
    println!("AZPDF_OPENED {} {}", doc.page_count(), doc.path);
    s.status = if doc.warnings > 0 {
        t_args(
            "azpdf-pages-skipped",
            &[
                ("count", Arg::from(doc.page_count())),
                ("skipped", Arg::from(doc.warnings)),
            ],
        )
    } else {
        t_args(
            "azpdf-page-count",
            &[("count", Arg::from(doc.page_count()))],
        )
    };
    s.pages.clear();
    s.thumbs.clear();
    s.pictures.clear();
    s.pictures_shown = false;
    s.running.clear();
    s.view.reset();
    s.laid_out_scale = None;
    s.search = SearchState::default();
    s.form = FormValues::new(&doc.fields);
    // Signatures belong to the document they were placed on.
    s.signatures.clear();
    s.placing = None;
    s.signature_revision = 0;
    s.signatures_kept = 0;
    if !doc.fields.is_empty() {
        println!("AZPDF_FORM {}", doc.fields.len());
    }
    s.doc = Some(doc);
    s.current_page = last;
    s.shown_page = last;
    s.visible = last..last + 1;
    s.thumbs_visible = 0..0;
    s.pending_scroll = Some(last);
    if let Some(entry) = s.recent_entry() {
        s.recent.touch(entry);
        s.recent_dirty = true;
    }
}

/// Writes `pdf/recent.json` on a Thread (one write at a time).
fn save_recent(info: &mut CallbackInfo, app: &RefAny, s: &mut AppState) {
    if s.saving_recent || !s.recent_loaded {
        s.recent_dirty = true;
        return;
    }
    s.saving_recent = true;
    s.recent_dirty = false;
    s.last_recent_save = StdInstant::now();
    kit::spawn_file_jobs(
        info,
        &s.data_root,
        vec![FileJob::Put {
            key: app_key(ABOUT.app_folder, RECENT_FILE),
            bytes: s.recent.to_json().into_bytes(),
        }],
        app.clone(),
        TAG_RECENT_SAVE,
        on_file_done,
    );
}

// ==== The pump: renders, scrolls, saves ====

/// Every [`PUMP_MS`]: the pending scroll (once the view has laid out the
/// document), new render threads for the pages in view, the recent list.
extern "C" fn on_pump(mut data: RefAny, mut info: TimerCallbackInfo) -> TimerCallbackReturn {
    let handle = data.clone();
    let Some(mut s) = data.downcast_mut::<AppState>() else {
        return TimerCallbackReturn::terminate_unchanged();
    };
    let mut refresh = false;
    if s.doc.is_some() && s.view_generation == s.generation {
        if let Some(page) = s.pending_scroll.take() {
            let y = s.strip().top_of(page);
            scroll_pages_to(&mut info.callback_info, y);
            s.current_page = page;
        }
    }
    for job in s.plan_jobs() {
        spawn(&mut info.callback_info, &handle, job);
    }
    // A resize that has stopped: the pages are laid out at the final size.
    // Only the page view is made again: when its scale changed (at a fixed
    // zoom, or for a change of height at Fit width, it did not), and when it
    // shows the pages' pictures, which give way to their DOMs again.
    let laid_out_at = s.layout_scale();
    if s.view.settle(StdInstant::now()) && (s.layout_scale() != laid_out_at || s.pictures_shown) {
        rerender_pages(&mut info.callback_info);
    }
    if s.current_page != s.shown_page {
        s.shown_page = s.current_page;
        println!("AZPDF_PAGE {}", s.current_page + 1);
        if let Some(path) = s.doc.as_ref().map(|d| d.path.clone()) {
            let page = s.current_page;
            s.recent.set_page(&path, page);
            s.recent_dirty = true;
        }
        refresh = true;
    }
    if s.recent_dirty
        && !s.saving_recent
        && s.last_recent_save.elapsed().as_millis() >= RECENT_SAVE_MS
    {
        save_recent(&mut info.callback_info, &handle, &mut s);
    }
    if refresh {
        TimerCallbackReturn::continue_and_refresh_dom()
    } else {
        TimerCallbackReturn::continue_unchanged()
    }
}

/// Scrolls the page view to offset `y` (CSS px).
pub(crate) fn scroll_pages_to(info: &mut CallbackInfo, y: f32) {
    let dom = DomId { inner: 0 };
    let node = info.get_node_id_by_id_attribute(dom, ids::PAGES_NAME);
    info.scroll_to(dom, node, LogicalPosition::create(0.0, y.max(0.0)));
}

/// Makes the page view's DOM again (its VirtualView alone, no `layout()`).
fn rerender_pages(info: &mut CallbackInfo) {
    let dom = DomId { inner: 0 };
    let node = info.get_node_id_by_id_attribute(dom, ids::PAGES_NAME);
    // `into_raw` is the 1-based encoding (0 = none); `NodeId` is 0-based.
    let raw = node.into_raw();
    if raw != 0 {
        info.trigger_virtual_view_rerender(dom, NodeId { inner: raw - 1 });
    }
}

/// Shows page `page` (0-based): scrolls there now.
pub(crate) fn jump_to(info: &mut CallbackInfo, s: &mut AppState, page: usize) {
    let Some(count) = s.doc.as_ref().map(Doc::page_count) else {
        return;
    };
    if count == 0 {
        return;
    }
    let page = page.min(count - 1);
    let y = s.strip().top_of(page);
    scroll_pages_to(info, y);
    s.current_page = page;
}

/// A new zoom: the view keeps the current page.
pub(crate) fn set_zoom(s: &mut AppState, zoom: Zoom) {
    s.zoom = zoom;
    // The pages are laid out again for the new zoom anyway: at the size the
    // view has, not the one it had before a resize.
    s.view.settle_now();
    s.pending_scroll = Some(s.current_page);
    let percent = (s.scale() * 100.0).round() as u32;
    println!("AZPDF_ZOOM {percent}");
}

// ==== The filled copy ====

/// A filled copy the person is asked a place for.
struct FilledCopy {
    generation: u64,
    len: usize,
    values: Vec<(String, String)>,
    signed: u64,
}

/// The person answered where the filled copy goes. The form's values count as saved only when it is written.
fn filled_answered(app: &mut RefAny, info: &mut CallbackInfo, copy: &FilledCopy, answer: &share::CopyAnswer) -> Update {
    let handle = app.clone();
    let Some(mut s) = app.downcast_mut::<AppState>() else {
        return Update::DoNothing;
    };
    if let Some(said) = answer.sentence() {
        s.status = said;
    }
    let saved = match answer {
        share::CopyAnswer::Saved(_) => {
            println!("AZPDF_FILLED {}", copy.len);
            true
        }
        share::CopyAnswer::Cancelled | share::CopyAnswer::Failed(_) => false,
    };
    // another PDF is open by now: its form and its close are its own
    if copy.generation != s.generation {
        return Update::RefreshDom;
    }
    if saved {
        s.form.keep(&copy.values);
        s.signatures_kept = copy.signed;
    }
    after_fill(info, &handle, &mut s, saved);
    Update::RefreshDom
}

/// The window or the PDF that waited for the filled copy goes on when it was `saved`.
fn after_fill(info: &mut CallbackInfo, app: &RefAny, s: &mut AppState, saved: bool) {
    let other = s.open_after.take();
    let closes = std::mem::take(&mut s.close_after_fill);
    match (model::after_copy(saved, s.unsaved(), closes), other) {
        (model::AfterCopy::Close, _) => {
            // "Save" on the close's question: the filled copy is saved, the window goes.
            println!("AZPDF_CLOSED_AFTER_FILL");
            info.close_window();
        }
        (model::AfterCopy::GoOn, Some(path)) => start_open(info, app, s, path),
        (model::AfterCopy::GoOn, None) | (model::AfterCopy::Stay, _) => {}
    }
}

// ==== Answers from the threads ====

/// A job's answer arrived (the write-back of [`jobs::job_thread`]).
pub extern "C" fn on_job_done(mut app: RefAny, mut msg: RefAny, mut info: CallbackInfo) -> Update {
    let Some(outcome) = msg
        .downcast_mut::<Done>()
        .and_then(|mut done| done.outcome.take())
    else {
        return Update::DoNothing;
    };
    let handle = app.clone();
    let Some(mut s) = app.downcast_mut::<AppState>() else {
        return Update::DoNothing;
    };
    match outcome {
        Outcome::Opened {
            generation,
            path,
            result,
        } => {
            if generation != s.generation {
                return Update::DoNothing;
            }
            s.loading = None;
            match result {
                Ok(doc) => {
                    show(&mut s, doc);
                    save_recent(&mut info, &handle, &mut s);
                }
                Err(why) => {
                    println!("AZPDF_OPEN_ERROR {}", why.in_english(&model::file_title(&path)));
                    // the sentence stands on the start screen, or in the status bar under a document that stays open
                    let sentence = why.say(&model::file_title(&path));
                    s.status.clone_from(&sentence);
                    s.error = Some(sentence);
                }
            }
            Update::RefreshDom
        }
        Outcome::PageDom {
            generation,
            page,
            dom,
        } => {
            if generation != s.generation {
                return Update::DoNothing;
            }
            s.running.retain(|r| *r != (Kind::Page, page, PAGE_DOM));
            let Some(dom) = dom else {
                return Update::DoNothing;
            };
            println!("AZPDF_RENDERED {} dom", page + 1);
            s.pages.insert(page, PAGE_DOM, dom);
            if s.visible.contains(&page) {
                Update::RefreshDom
            } else {
                Update::DoNothing
            }
        }
        Outcome::Rendered {
            generation,
            kind,
            page,
            width,
            image,
        } => {
            if generation != s.generation {
                return Update::DoNothing;
            }
            s.running.retain(|r| *r != (kind, page, width));
            let Some(image) = image else {
                return Update::DoNothing;
            };
            if kind == Kind::Picture {
                println!("AZPDF_PICTURED {} {}", page + 1, width);
                s.pictures.insert(page, width, image);
                // A drag shows it at once; else it waits for the next one.
                return if s.view.is_resizing() && s.visible.contains(&page) {
                    Update::RefreshDom
                } else {
                    Update::DoNothing
                };
            }
            s.thumbs.insert(page, width, image);
            if s.thumbs_visible.contains(&page) {
                Update::RefreshDom
            } else {
                Update::DoNothing
            }
        }
        Outcome::RenderDone { .. } => {
            s.render_threads = s.render_threads.saturating_sub(1);
            Update::DoNothing
        }
        Outcome::Texts { generation, texts } => {
            if generation != s.generation {
                return Update::DoNothing;
            }
            s.search.texts = Some(texts);
            s.run_search();
            go_to_hit(&mut info, &mut s, false);
            Update::RefreshDom
        }
        Outcome::Filled {
            generation,
            name,
            values,
            signed,
            result,
        } => {
            if generation != s.generation {
                return Update::DoNothing;
            }
            match result {
                Ok(bytes) => {
                    let copy = FilledCopy { generation, len: bytes.len(), values, signed };
                    share::save_as(&handle, name.as_str(), "application/pdf", bytes, move |app, info, answer| {
                        filled_answered(app, info, &copy, &answer)
                    });
                    Update::DoNothing
                }
                Err(why) => {
                    s.status = t_args("azpdf-not-filled", &[("why", Arg::from(why))]);
                    after_fill(&mut info, &handle, &mut s, false);
                    Update::RefreshDom
                }
            }
        }
        Outcome::Sample { result } => match result {
            Ok(bytes) => {
                let root = s.data_root.clone();
                kit::spawn_file_jobs(
                    &mut info,
                    &root,
                    vec![FileJob::Put {
                        key: app_key(ABOUT.app_folder, SAMPLE_FILE),
                        bytes,
                    }],
                    handle.clone(),
                    TAG_SAMPLE_SAVE,
                    on_file_done,
                );
                Update::DoNothing
            }
            Err(why) => {
                s.status = t_args("azpdf-sample-not-made", &[("why", Arg::from(why))]);
                Update::RefreshDom
            }
        },
    }
}

/// The kit's file jobs answered: the recent list read or written, the
/// sample written (then it opens).
extern "C" fn on_file_done(mut app: RefAny, mut msg: RefAny, mut info: CallbackInfo) -> Update {
    let Some(reply) = kit::take_reply(&mut msg) else {
        return Update::DoNothing;
    };
    let handle = app.clone();
    let Some(mut s) = app.downcast_mut::<AppState>() else {
        return Update::DoNothing;
    };
    match reply.tag {
        TAG_RECENT_LOAD => {
            for outcome in reply.outcomes {
                match outcome {
                    FileOutcome::Got { result: Ok(Some(bytes)), .. } => s.take_recent(Recent::parse(&String::from_utf8_lossy(&bytes))),
                    // the first start: there is no list yet
                    FileOutcome::Got { result: Ok(None), .. } => s.take_recent(Recent::default()),
                    // a list that cannot be read now is not written over
                    _ => {}
                }
            }
            Update::RefreshDom
        }
        TAG_RECENT_SAVE => {
            s.saving_recent = false;
            match reply.outcomes.iter().find_map(FileOutcome::error) {
                Some(why) => {
                    s.status = t_args("azpdf-recent-not-saved", &[("why", Arg::from(why))]);
                }
                None => println!("AZPDF_RECENT_SAVED"),
            }
            Update::DoNothing
        }
        TAG_SAMPLE_SAVE => {
            let key = app_key(ABOUT.app_folder, SAMPLE_FILE);
            match reply.outcomes.iter().find_map(FileOutcome::error) {
                Some(why) => {
                    s.status = t_args("azpdf-sample-not-saved", &[("why", Arg::from(why))]);
                }
                None => {
                    let path = local_path(&s.data_root, &key).display().to_string();
                    start_open(&mut info, &handle, &mut s, path);
                }
            }
            Update::RefreshDom
        }
        _ => Update::DoNothing,
    }
}

// ==== Opening ====

/// The toolbar's / the start screen's Open: the file dialog.
pub extern "C" fn on_open(data: RefAny, _info: CallbackInfo) -> Update {
    let filter = FileTypeList {
        document_types: StringVec::from_vec(vec![AzString::from("*.pdf")]),
        document_descriptor: AzString::from(t("azpdf-pdf-documents")),
    };
    let _request = FileDialog::open_file(
        t("azpdf-open-pdf"),
        OptionString::None,
        OptionFileTypeList::Some(filter),
        data,
        on_open_picked,
    );
    Update::DoNothing
}

/// The file dialog answered.
extern "C" fn on_open_picked(mut data: RefAny, mut info: CallbackInfo, result: RefAny) -> Update {
    let Some(picked) = FileOpenResult::downcast(result).into_option() else {
        return Update::DoNothing;
    };
    let Some(path) = picked.path.into_option() else {
        return Update::DoNothing; // cancelled
    };
    let path = path.as_string().as_str().to_string();
    let handle = data.clone();
    let Some(mut s) = data.downcast_mut::<AppState>() else {
        return Update::DoNothing;
    };
    open_or_ask(&mut info, &handle, &mut s, path);
    Update::RefreshDom
}

/// Files dropped on the window: the first PDF opens.
pub extern "C" fn on_dropped(mut data: RefAny, mut info: CallbackInfo) -> Update {
    let dropped: Option<String> = info
        .get_dropped_files()
        .as_slice()
        .iter()
        .map(|f| f.as_str().to_string())
        .find(|p| model::is_pdf_path(p));
    let Some(path) = dropped else {
        return Update::DoNothing;
    };
    let handle = data.clone();
    let Some(mut s) = data.downcast_mut::<AppState>() else {
        return Update::DoNothing;
    };
    open_or_ask(&mut info, &handle, &mut s, path);
    Update::RefreshDom
}

/// A recent document on the start screen.
pub extern "C" fn on_recent(mut data: RefAny, mut info: CallbackInfo) -> Update {
    let Some(index) = ui::index_of(&mut info) else {
        return Update::DoNothing;
    };
    let handle = data.clone();
    let Some(mut s) = data.downcast_mut::<AppState>() else {
        return Update::DoNothing;
    };
    let Some(path) = s.recent.docs.get(index).map(|d| d.path.clone()) else {
        return Update::DoNothing;
    };
    if !Path::new(&path).exists() {
        s.status = t_args(
            "azpdf-gone",
            &[("title", Arg::from(model::file_title(&path)))],
        );
        return Update::RefreshDom;
    }
    open_or_ask(&mut info, &handle, &mut s, path);
    Update::RefreshDom
}

// ==== Pages and zoom ====

/// A thumbnail, an outline entry or a search hit: its page.
pub extern "C" fn on_go_to_page(mut data: RefAny, mut info: CallbackInfo) -> Update {
    let Some(page) = ui::index_of(&mut info) else {
        return Update::DoNothing;
    };
    let Some(mut s) = data.downcast_mut::<AppState>() else {
        return Update::DoNothing;
    };
    jump_to(&mut info, &mut s, page);
    Update::RefreshDom
}

pub extern "C" fn on_prev(mut data: RefAny, mut info: CallbackInfo) -> Update {
    let Some(mut s) = data.downcast_mut::<AppState>() else {
        return Update::DoNothing;
    };
    let page = s.current_page.saturating_sub(1);
    jump_to(&mut info, &mut s, page);
    Update::RefreshDom
}

pub extern "C" fn on_next(mut data: RefAny, mut info: CallbackInfo) -> Update {
    let Some(mut s) = data.downcast_mut::<AppState>() else {
        return Update::DoNothing;
    };
    let page = s.current_page + 1;
    jump_to(&mut info, &mut s, page);
    Update::RefreshDom
}

pub extern "C" fn on_zoom_in(mut data: RefAny, _info: CallbackInfo) -> Update {
    let Some(mut s) = data.downcast_mut::<AppState>() else {
        return Update::DoNothing;
    };
    let zoom = Zoom::zoom_in(s.scale());
    set_zoom(&mut s, zoom);
    Update::RefreshDom
}

pub extern "C" fn on_zoom_out(mut data: RefAny, _info: CallbackInfo) -> Update {
    let Some(mut s) = data.downcast_mut::<AppState>() else {
        return Update::DoNothing;
    };
    let zoom = Zoom::zoom_out(s.scale());
    set_zoom(&mut s, zoom);
    Update::RefreshDom
}

/// The zoom drop-down: [`Zoom::choices`]`[index]`.
pub extern "C" fn on_zoom_choice(mut data: RefAny, _info: CallbackInfo, index: usize) -> Update {
    let Some(zoom) = Zoom::choices().get(index).copied() else {
        return Update::DoNothing;
    };
    let Some(mut s) = data.downcast_mut::<AppState>() else {
        return Update::DoNothing;
    };
    set_zoom(&mut s, zoom);
    Update::RefreshDom
}

/// The navigation pane's Pages / Outline switch.
pub extern "C" fn on_nav_tab(
    mut data: RefAny,
    _info: CallbackInfo,
    state: azul::widgets::SegmentedState,
) -> Update {
    let Some(mut s) = data.downcast_mut::<AppState>() else {
        return Update::DoNothing;
    };
    s.nav = if state.selected_index == 1 {
        Nav::Outline
    } else {
        Nav::Pages
    };
    Update::RefreshDom
}

/// Return in the page field: that page.
pub extern "C" fn on_page_field_key(
    mut data: RefAny,
    mut info: CallbackInfo,
    state: azul::widgets::TextInputState,
) -> azul::widgets::OnTextInputReturn {
    let mut update = Update::DoNothing;
    if is_return(&info) {
        let text = state.get_text().as_str().to_string();
        if let Some(mut s) = data.downcast_mut::<AppState>() {
            let count = s.doc.as_ref().map_or(0, Doc::page_count);
            if let Some(page) = model::parse_page_field(&text, count) {
                info.stop_propagation();
                jump_to(&mut info, &mut s, page);
                update = Update::RefreshDom;
            }
        }
    }
    azul::widgets::OnTextInputReturn {
        update,
        valid: azul::widgets::TextInputValid::Yes,
    }
}

/// Return in the search field: find in the document (the pages' text is
/// read on a Thread the first time).
pub extern "C" fn on_search_key(
    mut data: RefAny,
    mut info: CallbackInfo,
    state: azul::widgets::TextInputState,
) -> azul::widgets::OnTextInputReturn {
    let mut update = Update::DoNothing;
    if is_return(&info) {
        info.stop_propagation();
        let back = info.get_key_modifiers().shift;
        let query = state.get_text().as_str().to_string();
        let handle = data.clone();
        if let Some(mut s) = data.downcast_mut::<AppState>() {
            // Enter again goes to the next hit, with Shift to the one before
            if s.search.ran && s.search.query == query && !s.search.hits.is_empty() {
                go_to_hit(&mut info, &mut s, back);
                update = Update::RefreshDom;
            } else {
                update = start_search(&mut info, &handle, &mut s, query);
            }
        }
    }
    azul::widgets::OnTextInputReturn {
        update,
        valid: azul::widgets::TextInputValid::Yes,
    }
}

fn is_return(info: &CallbackInfo) -> bool {
    matches!(
        info.get_current_keyboard_state()
            .current_virtual_keycode
            .into_option(),
        Some(VirtualKeyCode::Return) | Some(VirtualKeyCode::NumpadEnter)
    )
}

/// Shows the page of the next hit of the search, or of the one before (`model::step_hit`).
fn go_to_hit(info: &mut CallbackInfo, s: &mut AppState, back: bool) {
    let Some(at) = model::step_hit(&s.search.hits, s.search.at, s.current_page, back) else {
        return;
    };
    s.search.at = Some(at);
    let page = s.search.hits[at].page;
    jump_to(info, s, page);
}

/// Searches for `query`: now if the pages' text is read, else after it is.
fn start_search(info: &mut CallbackInfo, app: &RefAny, s: &mut AppState, query: String) -> Update {
    s.search.query = query;
    if s.search.query.trim().is_empty() {
        s.search = SearchState {
            texts: s.search.texts.take(),
            ..SearchState::default()
        };
        return Update::RefreshDom;
    }
    if s.search.texts.is_some() {
        s.run_search();
        go_to_hit(info, s, false);
        return Update::RefreshDom;
    }
    let Some(pdf) = s.doc.as_ref().map(|d| d.pdf.clone()) else {
        return Update::DoNothing;
    };
    if !s.search.running {
        s.search.running = true;
        s.status = t("azpdf-reading-text");
        spawn(
            info,
            app,
            Job::Texts {
                generation: s.generation,
                pdf,
            },
        );
    }
    Update::RefreshDom
}

/// The hits pane's close button.
pub extern "C" fn on_search_close(mut data: RefAny, _info: CallbackInfo) -> Update {
    let Some(mut s) = data.downcast_mut::<AppState>() else {
        return Update::DoNothing;
    };
    s.search = SearchState {
        texts: s.search.texts.take(),
        ..SearchState::default()
    };
    Update::RefreshDom
}

/// The toolbar's "Export filled PDF": the document with the form's values,
/// flattened, made on a Thread and offered in a save dialog.
pub extern "C" fn on_export_filled(mut data: RefAny, mut info: CallbackInfo) -> Update {
    let handle = data.clone();
    let Some(mut s) = data.downcast_mut::<AppState>() else {
        return Update::DoNothing;
    };
    if export_filled(&mut s, &mut info, &handle) {
        Update::RefreshDom
    } else {
        Update::DoNothing
    }
}

/// The close guard: a close was asked while the form holds values no saved copy has, or the
/// question was answered (Save makes the filled copy and closes once it is saved).
pub extern "C" fn on_close_guard(mut data: RefAny, mut info: CallbackInfo, event: CloseGuardEvent) -> Update {
    let handle = data.clone();
    let Some(mut s) = data.downcast_mut::<AppState>() else {
        return Update::DoNothing;
    };
    match event.kind {
        CloseGuardEventKind::Ask => s.asking_close = true,
        CloseGuardEventKind::Save => {
            s.asking_close = false;
            let started = export_filled(&mut s, &mut info, &handle);
            s.close_after_fill = started;
        }
        CloseGuardEventKind::Discard => {
            s.asking_close = false;
            // the guard closes the window and asks the state again: nothing may be left to save
            s.let_go();
        }
        CloseGuardEventKind::Cancel => s.asking_close = false,
    }
    Update::RefreshDom
}

/// Starts the filled copy of the open document (on a Thread, then offered in a save dialog);
/// `false` without a document.
fn export_filled(s: &mut AppState, info: &mut CallbackInfo, handle: &RefAny) -> bool {
    let Some((pdf, title)) = s.doc.as_ref().map(|d| (d.pdf.clone(), d.title.clone())) else {
        return false;
    };
    s.status = t("azpdf-filling-form");
    let job = Job::Fill {
        generation: s.generation,
        pdf,
        values: s.form.all(),
        stamps: s.stamps(),
        signed: s.signature_revision,
        name: filled_name(&title),
    };
    spawn(info, handle, job);
    true
}

// ==== Signatures (AF2) ====

/// The signature pad's size (CSS px).
pub const PAD_SIZE: (f32, f32) = (360.0, 140.0);

/// Sign: the signature pad opens (the saved signature is read from the keyring the first time).
pub extern "C" fn on_sign(mut data: RefAny, mut info: CallbackInfo) -> Update {
    let Some(mut s) = data.downcast_mut::<AppState>() else {
        return Update::DoNothing;
    };
    if s.doc.is_none() {
        return Update::DoNothing;
    }
    s.pad = Some(signature::Pad::new(PAD_SIZE.0, PAD_SIZE.1));
    s.placing = None;
    if !s.signature_asked && s.keyring_waiting.is_none() {
        s.signature_asked = true;
        s.keyring_waiting = Some(SignatureKeyring::Read);
        info.keyring_get(AzString::from(SIGNATURE_KEY));
    }
    println!("AZPDF_SIGN_PAD open");
    Update::RefreshDom
}

/// A press on the pad starts a stroke where it is.
pub extern "C" fn on_pad_down(mut data: RefAny, info: CallbackInfo) -> Update {
    let Some(at) = info.get_cursor_relative_to_node().into_option() else {
        return Update::DoNothing;
    };
    let Some(mut s) = data.downcast_mut::<AppState>() else {
        return Update::DoNothing;
    };
    let Some(pad) = s.pad.as_mut() else {
        return Update::DoNothing;
    };
    pad.begin(at.x, at.y);
    Update::RefreshDom
}

/// The pointer moves over the pad: with the button down the stroke follows it.
pub extern "C" fn on_pad_move(mut data: RefAny, info: CallbackInfo) -> Update {
    let Some(mut s) = data.downcast_mut::<AppState>() else {
        return Update::DoNothing;
    };
    let Some(pad) = s.pad.as_mut() else {
        return Update::DoNothing;
    };
    if !pad.is_drawing() {
        return Update::DoNothing;
    }
    let Some(at) = info.get_cursor_relative_to_node().into_option() else {
        return Update::DoNothing;
    };
    if pad.extend(at.x, at.y) {
        Update::RefreshDom
    } else {
        Update::DoNothing
    }
}

/// The button comes up (on the pad or anywhere: a stroke drawn off the pad ends too).
pub extern "C" fn on_pad_up(mut data: RefAny, _info: CallbackInfo) -> Update {
    let Some(mut s) = data.downcast_mut::<AppState>() else {
        return Update::DoNothing;
    };
    match s.pad.as_mut() {
        Some(pad) if pad.is_drawing() => {
            pad.end();
            Update::RefreshDom
        }
        _ => Update::DoNothing,
    }
}

pub extern "C" fn on_pad_clear(mut data: RefAny, _info: CallbackInfo) -> Update {
    if let Some(mut s) = data.downcast_mut::<AppState>() {
        if let Some(pad) = s.pad.as_mut() {
            pad.clear();
        }
    }
    Update::RefreshDom
}

/// The pad's dialog was closed (its close button, Escape): as Cancel.
pub extern "C" fn on_pad_closed(data: RefAny, info: CallbackInfo, _state: DialogState) -> Update {
    on_pad_cancel(data, info)
}

pub extern "C" fn on_pad_cancel(mut data: RefAny, _info: CallbackInfo) -> Update {
    if let Some(mut s) = data.downcast_mut::<AppState>() {
        s.pad = None;
    }
    Update::RefreshDom
}

/// The drawing the pad offers: what was drawn now, else the saved signature.
#[must_use]
pub fn pad_drawing(s: &AppState) -> Option<String> {
    s.pad
        .as_ref()
        .and_then(signature::Pad::svg)
        .or_else(|| s.saved_signature.clone())
}

/// Use signature: a new drawing is kept in the keyring for the next document; the next click
/// on a page places it.
pub extern "C" fn on_pad_use(mut data: RefAny, mut info: CallbackInfo) -> Update {
    let Some(mut s) = data.downcast_mut::<AppState>() else {
        return Update::DoNothing;
    };
    let Some(svg) = pad_drawing(&s) else {
        return Update::DoNothing;
    };
    let drawn_now = s.pad.as_ref().is_some_and(|p| !p.is_empty());
    if drawn_now && s.keyring_waiting.is_none() {
        s.keyring_waiting = Some(SignatureKeyring::Keep);
        info.keyring_store(AzString::from(SIGNATURE_KEY), AzString::from(svg.as_str()));
        s.saved_signature = Some(svg.clone());
    }
    s.pad = None;
    s.placing = Some(svg);
    s.status = t("azpdf-sign-click-page");
    println!("AZPDF_SIGN_PAD placing");
    Update::RefreshDom
}

/// The keyring answered: the saved signature read, or the new one kept (a failure keeps it
/// for this run only, said in the status bar).
pub extern "C" fn on_keyring_result(mut data: RefAny, info: CallbackInfo) -> Update {
    let Some(result) = info.get_keyring_result().into_option() else {
        return Update::DoNothing;
    };
    let Some(mut s) = data.downcast_mut::<AppState>() else {
        return Update::DoNothing;
    };
    let Some(op) = s.keyring_waiting.take() else {
        return Update::DoNothing;
    };
    match (op, result) {
        (SignatureKeyring::Read, KeyringResult::Retrieved(svg)) => {
            if s.saved_signature.is_none() && !svg.as_str().trim().is_empty() {
                s.saved_signature = Some(svg.as_str().to_string());
                println!("AZPDF_SIGNATURE_SAVED_READ");
            }
        }
        (SignatureKeyring::Read, _) => {}
        (SignatureKeyring::Keep, KeyringResult::Stored) => {
            println!("AZPDF_SIGNATURE_KEPT");
        }
        (SignatureKeyring::Keep, _) => {
            s.status = t("azpdf-sign-not-kept");
        }
    }
    Update::RefreshDom
}

/// What a page frame hands its click: the app and the page.
pub struct PageRef {
    pub app: RefAny,
    pub page: usize,
}

/// A click on a page while a signature waits to be placed: it lands there.
pub extern "C" fn on_page_click(mut data: RefAny, info: CallbackInfo) -> Update {
    let Some((mut app, page)) = data.downcast_ref::<PageRef>().map(|r| (r.app.clone(), r.page)) else {
        return Update::DoNothing;
    };
    let Some(at) = info.get_cursor_relative_to_node().into_option() else {
        return Update::DoNothing;
    };
    let Some(mut s) = app.downcast_mut::<AppState>() else {
        return Update::DoNothing;
    };
    let Some(svg) = s.placing.clone() else {
        return Update::DoNothing;
    };
    let Some(page_pt) = s
        .doc
        .as_ref()
        .and_then(|d| d.sizes.get(page))
        .map(|p| (p.width_pt, p.height_pt))
    else {
        return Update::DoNothing;
    };
    let strip = s.strip();
    let Some(&page_px) = strip.sizes.get(page) else {
        return Update::DoNothing;
    };
    let rect = signature::place((at.x, at.y), page_px, page_pt, PAD_SIZE);
    s.signatures.push((signature::PlacedSignature { page, rect }, svg));
    s.signature_revision += 1;
    s.placing = None;
    s.status = t_args("azpdf-sign-placed", &[("page", Arg::from(page + 1))]);
    println!(
        "AZPDF_SIGNED {} {:.0} {:.0} {:.0} {:.0}",
        page + 1,
        rect.x,
        rect.y,
        rect.width,
        rect.height
    );
    Update::RefreshDom
}

/// What a placed signature's remove button carries.
pub struct SignatureRef {
    pub app: RefAny,
    pub index: usize,
}

/// A placed signature's remove button.
pub extern "C" fn on_signature_remove(mut data: RefAny, _info: CallbackInfo) -> Update {
    let Some((mut app, index)) = data
        .downcast_ref::<SignatureRef>()
        .map(|r| (r.app.clone(), r.index))
    else {
        return Update::DoNothing;
    };
    let Some(mut s) = app.downcast_mut::<AppState>() else {
        return Update::DoNothing;
    };
    if index < s.signatures.len() {
        s.signatures.remove(index);
        s.signature_revision += 1;
        println!("AZPDF_SIGNATURE_REMOVED {index}");
    }
    Update::RefreshDom
}

/// The toolbar's gear: azlin-appkit's settings page.
pub extern "C" fn on_settings_open(mut data: RefAny, _info: CallbackInfo) -> Update {
    if let Some(kit_ref) = kit_of(&mut data) {
        kit::open_settings(&kit_ref, None);
    }
    Update::RefreshDom
}

// ==== Keys ====

/// The kit's keys first (Mod+, settings, F1 shortcuts, Escape); then Mod+O,
/// the zoom keys and the page keys.
pub extern "C" fn on_key(mut data: RefAny, mut info: CallbackInfo) -> Update {
    let Some(kit_ref) = kit_of(&mut data) else {
        return Update::DoNothing;
    };
    if let Some(update) = kit::handle_key(&kit_ref, &mut info) {
        return update;
    }
    if kit::settings_open(&kit_ref) {
        return Update::DoNothing;
    }
    let Some(key) = info
        .get_current_keyboard_state()
        .current_virtual_keycode
        .into_option()
    else {
        return Update::DoNothing;
    };
    let handle = data.clone();
    let primary = info.get_key_modifiers().primary_down();
    if primary && matches!(key, VirtualKeyCode::O) {
        info.prevent_default();
        return on_open(data, info);
    }
    let Some(mut s) = data.downcast_mut::<AppState>() else {
        return Update::DoNothing;
    };
    if s.doc.is_none() {
        return Update::DoNothing;
    }
    let shift = info.get_key_modifiers().shift;
    let page = s.current_page;
    let last = s
        .doc
        .as_ref()
        .map_or(0, |d| d.page_count().saturating_sub(1));
    match key {
        VirtualKeyCode::Equals | VirtualKeyCode::Plus | VirtualKeyCode::NumpadAdd if primary => {
            let zoom = Zoom::zoom_in(s.scale());
            set_zoom(&mut s, zoom);
        }
        VirtualKeyCode::Minus | VirtualKeyCode::NumpadSubtract if primary => {
            let zoom = Zoom::zoom_out(s.scale());
            set_zoom(&mut s, zoom);
        }
        VirtualKeyCode::Key0 if primary => set_zoom(&mut s, Zoom::Percent(100)),
        VirtualKeyCode::F if primary => info.set_focus_to_path(
            DomId { inner: 0 },
            CssPath { selectors: vec![CssPathSelector::Id(ids::SEARCH_FIELD)].into() },
        ),
        VirtualKeyCode::F3 => go_to_hit(&mut info, &mut s, shift),
        VirtualKeyCode::G if primary => go_to_hit(&mut info, &mut s, shift),
        VirtualKeyCode::S if primary && s.unsaved() => {
            let _started = export_filled(&mut s, &mut info, &handle);
        }
        VirtualKeyCode::PageDown => jump_to(&mut info, &mut s, page + 1),
        VirtualKeyCode::PageUp => jump_to(&mut info, &mut s, page.saturating_sub(1)),
        VirtualKeyCode::Home if primary => jump_to(&mut info, &mut s, 0),
        VirtualKeyCode::End if primary => jump_to(&mut info, &mut s, last),
        _ => return Update::DoNothing,
    }
    info.prevent_default();
    Update::RefreshDom
}
