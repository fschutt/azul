//! The blocking work of AzPdf, each on an azul `Thread`: reading and parsing
//! a PDF, making the pages (page -> SVG -> DOM) and the thumbnails (page ->
//! SVG -> pixels), the pages' text for search, and the sample document. Every
//! answer comes back to the UI thread as an [`Outcome`] through the thread's
//! write-back; no callback ever parses a page.
//!
//! A page in the view is a DOM ([`page_dom`]): `ParsedPdf::page_to_svg`
//! (printpdf's page renderer), read as markup into an `<svg>` subtree that
//! azul lays out like any other - its shapes drawn with clip shapes, its text
//! real text (selectable) in the fonts the page embeds, at any zoom. A
//! thumbnail is a picture: the same SVG through `ParsedSvg::render` (azul's
//! CPU SVG renderer) at the rail's width, on white paper - the function the
//! `--export-png` switch runs ([`render_page_raw`]).

use std::path::Path;

use azul::{
    error::{ResultParsedSvgSvgParseError, ResultU8VecString, ResultXmlXmlError},
    image::{ImageRef, RawImage},
    option::OptionColorU,
    pdf::{ParsedPdf, Pdf, PdfFieldValue, PdfFormFieldKind, PdfStamp},
    prelude::*,
    svg::{ParsedSvg, SvgFitTo, SvgParseOptions, SvgRenderOptions},
    vec::{PdfFieldValueVec, PdfStampVec, U8VecRef},
    xml::Xml,
};

use azul_appkit::l10n::{t_args, Arg};

use crate::model::{file_title, is_pdf_bytes, is_protected, Field, FieldKind, FieldWidget, PageSize};

/// What a render of a page makes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    /// The page in the page view: its DOM (any size; no width).
    Page,
    /// The page in the thumbnail rail: a picture `width` px wide.
    Thumb,
    /// The page in the page view as a picture `width` px wide, at the scale
    /// its DOM is laid out at: what a window drag shows instead of the DOM.
    Picture,
}

/// A parsed document, as the UI keeps it.
#[derive(Clone)]
pub struct Doc {
    pub path: String,
    pub title: String,
    /// azul's parse, shared (a clone is a reference count) with the render
    /// threads.
    pub pdf: ParsedPdf,
    pub sizes: Vec<PageSize>,
    /// The outline: title, 0-based page.
    pub outline: Vec<(String, usize)>,
    /// What the parser skipped or guessed.
    pub warnings: usize,
    /// The fields of the PDF's form (none for most PDFs).
    pub fields: Vec<Field>,
}

impl Doc {
    /// The document `pdf` read from `path`.
    #[must_use]
    pub fn from_pdf(path: &str, pdf: ParsedPdf) -> Doc {
        let sizes = (0..pdf.page_count())
            .map(|i| {
                let size = pdf.page_size(i);
                PageSize {
                    width_pt: size.width_pt,
                    height_pt: size.height_pt,
                }
            })
            .collect();
        let outline = (0..pdf.outline_count())
            .map(|i| {
                (
                    pdf.outline_title(i).as_str().to_string(),
                    pdf.outline_page(i),
                )
            })
            .collect();
        let title = pdf.get_title().as_str().trim().to_string();
        // the name the engine gives every PDF it writes says nothing about the document
        let title = if title.is_empty() || title == "AzulDoc" {
            file_title(path)
        } else {
            title
        };
        // What the parser skipped or guessed, one line each: the status bar only counts them.
        for warning in pdf.get_warnings().as_slice() {
            println!("AZPDF_WARNING {}", warning.as_str());
        }
        let warnings = pdf.get_warnings().as_slice().len();
        let fields = form_fields(&pdf);
        Doc {
            path: path.to_string(),
            title,
            pdf,
            sizes,
            outline,
            warnings,
            fields,
        }
    }

    /// The number of pages.
    #[must_use]
    pub fn page_count(&self) -> usize {
        self.sizes.len()
    }
}

/// Why a PDF did not open. The job's thread has no language: the window says it ([`OpenError::say`]).
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum OpenError {
    /// The file could not be read (the system's words).
    File(String),
    /// The file is something else.
    NotPdf,
    /// The file asks for a password.
    Protected,
    /// The file is damaged (the parser's words).
    Unread(String),
}

impl OpenError {
    /// The sentence for the person about the file `title`.
    #[must_use]
    pub fn say(&self, title: &str) -> String {
        match self {
            OpenError::File(why) => t_args("azpdf-open-file-failed", &[("title", Arg::from(title)), ("why", Arg::from(why.as_str()))]),
            OpenError::NotPdf => t_args("azpdf-open-no-pdf", &[("title", Arg::from(title))]),
            OpenError::Protected => t_args("azpdf-open-protected", &[("title", Arg::from(title))]),
            OpenError::Unread(why) => t_args("azpdf-open-damaged", &[("title", Arg::from(title)), ("why", Arg::from(why.as_str()))]),
        }
    }

    /// The same for a terminal, which has no words of the window.
    #[must_use]
    pub fn in_english(&self, title: &str) -> String {
        match self {
            OpenError::File(why) => why.clone(),
            OpenError::NotPdf => format!("{title} is not a PDF."),
            OpenError::Protected => format!("{title} is protected by a password."),
            OpenError::Unread(why) => format!("{title} could not be read: {why}"),
        }
    }
}

/// One piece of blocking work.
pub enum Job {
    /// Read the PDF at `path` and parse it.
    Open { generation: u64, path: String },
    /// Make these pages (kind, page, width in px - 0 for a page DOM), in order.
    Render {
        generation: u64,
        pdf: ParsedPdf,
        pages: Vec<(Kind, usize, u32)>,
    },
    /// Every page's text, for search.
    Texts { generation: u64, pdf: ParsedPdf },
    /// The PDF with its form filled from `values`, `stamps` drawn on, and
    /// flattened: what "Export filled PDF" saves as `name`.
    Fill {
        generation: u64,
        pdf: ParsedPdf,
        values: Vec<(String, String)>,
        stamps: Vec<PdfStamp>,
        /// The signatures' revision the stamps are of (the saved copy holds it).
        signed: u64,
        name: String,
    },
    /// Build the sample document's bytes.
    Sample,
}

/// What a job answers.
pub enum Outcome {
    Opened {
        generation: u64,
        path: String,
        result: Result<Doc, OpenError>,
    },
    /// A page's DOM made (`None`: the page has none).
    PageDom {
        generation: u64,
        page: usize,
        dom: Option<Dom>,
    },
    /// A thumbnail or a page's picture drawn (`None`: it could not be drawn).
    Rendered {
        generation: u64,
        kind: Kind,
        page: usize,
        width: u32,
        image: Option<ImageRef>,
    },
    /// A render thread finished (its slot is free again).
    RenderDone {
        generation: u64,
    },
    Texts {
        generation: u64,
        texts: Vec<String>,
    },
    Sample {
        result: Result<Vec<u8>, String>,
    },
    /// The filled PDF's bytes, to save as `name`, and the values it was filled with.
    Filled {
        generation: u64,
        name: String,
        values: Vec<(String, String)>,
        /// The signatures' revision drawn into it.
        signed: u64,
        result: Result<Vec<u8>, String>,
    },
}

/// A thread's start data: the job, taken out once.
pub struct JobInit {
    pub job: Option<Job>,
}

/// A thread's answer, taken out once by the write-back.
pub struct Done {
    pub outcome: Option<Outcome>,
}

/// Sends `outcome` to the UI thread.
fn send(sender: &mut ThreadSender, outcome: Outcome) {
    let _sent = sender.send(ThreadReceiveMsg::WriteBack(ThreadWriteBackMsg::create(
        crate::on_job_done,
        RefAny::new(Done {
            outcome: Some(outcome),
        }),
    )));
}

/// Runs on a worker thread: the job, then its answer(s) to the UI thread.
pub extern "C" fn job_thread(
    mut init: RefAny,
    mut sender: ThreadSender,
    _receiver: ThreadReceiver,
) {
    let Some(job) = init
        .downcast_mut::<JobInit>()
        .and_then(|mut init| init.job.take())
    else {
        return;
    };
    match job {
        Job::Open { generation, path } => {
            let result = open(&path);
            send(
                &mut sender,
                Outcome::Opened {
                    generation,
                    path,
                    result,
                },
            );
        }
        Job::Render {
            generation,
            pdf,
            pages,
        } => {
            // One answer per page, so pages appear as they are made.
            for (kind, page, width) in pages {
                let outcome = match kind {
                    Kind::Page => Outcome::PageDom {
                        generation,
                        page,
                        dom: page_dom(&pdf, page),
                    },
                    Kind::Thumb | Kind::Picture => Outcome::Rendered {
                        generation,
                        kind,
                        page,
                        width,
                        image: render_page(&pdf, page, width),
                    },
                };
                send(&mut sender, outcome);
            }
            send(&mut sender, Outcome::RenderDone { generation });
        }
        Job::Texts { generation, pdf } => {
            let texts = page_texts(&pdf);
            send(&mut sender, Outcome::Texts { generation, texts });
        }
        Job::Fill {
            generation,
            pdf,
            values,
            stamps,
            signed,
            name,
        } => {
            let result = fill_pdf(&pdf, &values, stamps, true);
            send(
                &mut sender,
                Outcome::Filled {
                    generation,
                    name,
                    values,
                    signed,
                    result,
                },
            );
        }
        Job::Sample => {
            send(
                &mut sender,
                Outcome::Sample {
                    result: sample_pdf(),
                },
            );
        }
    }
}

// ==== The work itself (also called by the --export-* switches) ====

/// Reads and parses the PDF at `path`: the document, or why not, as a
/// sentence.
pub fn open(path: &str) -> Result<Doc, OpenError> {
    let bytes = azul_appkit::files::read_outside(Path::new(path)).map_err(OpenError::File)?;
    if !is_pdf_bytes(&bytes) {
        return Err(OpenError::NotPdf);
    }
    let pdf = ParsedPdf::create_from_bytes(U8VecRef::from(&bytes[..]));
    if !pdf.is_valid() {
        let why = pdf.get_error().as_str().to_string();
        return Err(if is_protected(&bytes) { OpenError::Protected } else { OpenError::Unread(why) });
    }
    let doc = Doc::from_pdf(path, pdf);
    if doc.page_count() == 0 && is_protected(&bytes) {
        return Err(OpenError::Protected);
    }
    Ok(doc)
}

/// The fields of `pdf`'s form, as the model keeps them.
#[must_use]
pub fn form_fields(pdf: &ParsedPdf) -> Vec<Field> {
    pdf.form_fields()
        .as_slice()
        .iter()
        .map(|f| Field {
            name: f.name.as_str().to_string(),
            kind: match f.kind {
                PdfFormFieldKind::Text => FieldKind::Text,
                PdfFormFieldKind::CheckBox => FieldKind::CheckBox,
                PdfFormFieldKind::RadioButton => FieldKind::Radio,
                PdfFormFieldKind::ComboBox | PdfFormFieldKind::ListBox => FieldKind::Choice,
                PdfFormFieldKind::PushButton | PdfFormFieldKind::Signature => FieldKind::Other,
            },
            value: f.value.as_str().to_string(),
            options: f
                .options
                .as_slice()
                .iter()
                .map(|o| o.as_str().to_string())
                .collect(),
            widgets: f
                .widgets
                .as_slice()
                .iter()
                .filter(|w| !w.hidden)
                .map(|w| FieldWidget {
                    page: w.page,
                    rect: (w.rect.x, w.rect.y, w.rect.width, w.rect.height),
                    on_state: w.on_state.as_str().to_string(),
                })
                .collect(),
            read_only: f.read_only,
            multiline: f.multiline,
            password: f.password,
            max_len: f.max_length,
            font_size: f.font_size_pt,
        })
        .collect()
}

/// `pdf` with its form filled from `values` (field name, value), `stamps`
/// drawn on, flattened or not: azul's `ParsedPdf::fill_form` (printpdf on
/// the PDF's own bytes).
pub fn fill_pdf(
    pdf: &ParsedPdf,
    values: &[(String, String)],
    stamps: Vec<PdfStamp>,
    flatten: bool,
) -> Result<Vec<u8>, String> {
    let values: Vec<PdfFieldValue> = values
        .iter()
        .map(|(name, value)| PdfFieldValue::create(name.as_str(), value.as_str()))
        .collect();
    match pdf.fill_form(
        PdfFieldValueVec::from_vec(values),
        PdfStampVec::from_vec(stamps),
        flatten,
    ) {
        ResultU8VecString::Ok(bytes) => Ok(bytes.as_ref().to_vec()),
        ResultU8VecString::Err(why) => Err(why.as_str().to_string()),
    }
}

/// Page `page` (0-based) as SVG text: azul's PDF -> SVG.
#[must_use]
pub fn page_svg(pdf: &ParsedPdf, page: usize) -> Option<String> {
    pdf.page_to_svg(page)
        .into_option()
        .map(|svg| svg.as_str().to_string())
}

/// Page `page` as a DOM: its SVG (azul's PDF -> SVG) read as markup into an
/// `<svg>` subtree (`Dom::create_from_parsed_xml_fragment`). Its shapes are
/// drawn with clip shapes; its text is text in the page's own fonts - the SVG
/// embeds them, azul loads them with the DOM and gives them back when no page
/// shows them any more. Sized by its node's CSS: crisp at any zoom. `None` if
/// the page does not exist.
#[must_use]
pub fn page_dom(pdf: &ParsedPdf, page: usize) -> Option<Dom> {
    let svg = pdf.page_to_svg(page).into_option()?;
    // XML as written; markup that is not well-formed through the lenient
    // (HTML) reader, which builds the same tree.
    let xml = match Xml::from_str(svg.clone()) {
        ResultXmlXmlError::Ok(xml) => xml,
        ResultXmlXmlError::Err(_) => Xml::create_from_html(svg),
    };
    Some(Dom::create_from_parsed_xml_fragment(xml))
}

/// An SVG (a signature's drawing) as a DOM, read the way a page is ([`page_dom`]).
#[must_use]
pub fn svg_dom(svg: &str) -> Dom {
    let svg = azul::str::String::from(svg);
    let xml = match Xml::from_str(svg.clone()) {
        ResultXmlXmlError::Ok(xml) => xml,
        ResultXmlXmlError::Err(_) => Xml::create_from_html(svg),
    };
    Dom::create_from_parsed_xml_fragment(xml)
}

/// Page `page` drawn `width` px wide on white paper: the page's SVG through
/// azul's SVG renderer. `None` if the page does not exist or cannot be drawn.
#[must_use]
pub fn render_page_raw(pdf: &ParsedPdf, page: usize, width: u32) -> Option<RawImage> {
    let svg = pdf.page_to_svg(page).into_option()?;
    let parsed = match ParsedSvg::from_string(svg, SvgParseOptions::create_default()) {
        ResultParsedSvgSvgParseError::Ok(parsed) => parsed,
        ResultParsedSvgSvgParseError::Err(_) => return None,
    };
    let mut options = SvgRenderOptions::create_default();
    options.fit = SvgFitTo::Width(width);
    options.background_color = OptionColorU::Some(ColorU {
        r: 255,
        g: 255,
        b: 255,
        a: 255,
    });
    parsed.render(options).into_option()
}

/// [`render_page_raw`] as an image the DOM shows.
#[must_use]
pub fn render_page(pdf: &ParsedPdf, page: usize, width: u32) -> Option<ImageRef> {
    ImageRef::create_rawimage(render_page_raw(pdf, page, width)?).into_option()
}

/// Every page's text, one string per page (its text blocks, a line each).
#[must_use]
pub fn page_texts(pdf: &ParsedPdf) -> Vec<String> {
    (0..pdf.page_count())
        .map(|page| {
            pdf.page_text(page)
                .as_slice()
                .iter()
                .map(|block| block.as_str().to_string())
                .collect::<Vec<_>>()
                .join("\n")
        })
        .collect()
}

/// A4 at 96 dpi, the sample document's page size in CSS px.
const SAMPLE_PAGE_PX: (f32, f32) = (794.0, 1123.0);

/// The text of the sample document: a heading and four paragraphs for each part of the festival program.
pub(crate) static SAMPLE_PARTS: [(&str, [&str; 4]); 6] = [
    (
        "Friday: the lantern walk",
        [
            "The festival opens at six in the evening with the lantern walk. Children carry paper lanterns from the market hall to the quay.",
            "At seven the harbor band plays on the main stage. The first set is quiet and slow, so that people can find a seat.",
            "The food stalls open at five. Most of them serve a fish dish, a vegetable dish and something sweet.",
            "The quay is closed to cars from four o'clock. Bicycles can be left at the old customs house.",
        ],
    ),
    (
        "Saturday: music all day",
        [
            "The day starts at ten with a concert for children on the small stage. The harbor choir sings at noon.",
            "In the afternoon three bands play one after the other. Each set lasts forty minutes, with a break to change the stage.",
            "A flea market runs along the north side of the quay. Stalls are free for people who live in the harbor district.",
            "The evening ends with a film on a sheet between two masts. It starts when it is dark enough.",
        ],
    ),
    (
        "Sunday: boats and gardens",
        [
            "Old boats take visitors across the bay in groups of twelve. Tickets are free and handed out at the pier on the day.",
            "The garden club opens its beds behind the market hall. Members answer questions about tomatoes, beans and slugs.",
            "At three o'clock the festival raffle is drawn on the main stage. The first prize is a rowing boat.",
            "The last lantern is lit at eight. The quay is cleared by ten.",
        ],
    ),
    (
        "Food and drink",
        [
            "Twelve stalls sell food, and four of them sell only drinks. Prices are posted at every stall.",
            "Reusable cups cost a deposit of two euros. The deposit is paid back at any stall.",
            "Every stall lists its allergens on a card. Ask at the information tent if a card is missing.",
            "Water is free at the fountain by the market hall. Bring a bottle if you can.",
        ],
    ),
    (
        "Getting there",
        [
            "Trains to the harbor station run every twenty minutes. The quay is a five minute walk from the station.",
            "Buses 4 and 7 stop at the market hall. On Saturday there is an extra bus after the film.",
            "Parking is limited to the lot behind the old customs house. Please use it only if you cannot come by bike or train.",
            "The paths are level and wide enough for wheelchairs and strollers. A map hangs at each entrance.",
        ],
    ),
    (
        "Volunteers",
        [
            "More than sixty people from the district help to run the festival. Most of them work one shift of three hours.",
            "New helpers are welcome at the information tent. A short briefing starts every shift.",
            "Helpers get a meal and a pass for the boat rides. Teams of friends can ask to work together.",
            "After the festival the team meets to talk about what went well. The notes are kept for the next year.",
        ],
    ),
];

/// The sample document (`--sample`): the program of a small festival, a few pages of headings, text and
/// coloured boxes, made by azul's own PDF writer.
pub fn sample_pdf() -> Result<Vec<u8>, String> {
    let mut body = Dom::create_body().with_css("padding: 48px; font-family: sans-serif;");
    body.add_child(Dom::create_h1_with_text("Harbor Lights Festival"));
    body.add_child(Dom::create_p_with_text(
        "The program for three days on the quay: music, food and a lantern walk at dusk. \
         Every event is free, and every stage has seats.",
    ));
    let swatches = [
        ("#d93025", "Stage"),
        ("#1e8e3e", "Market"),
        ("#1a73e8", "Quay"),
        ("#f9ab00", "Garden"),
    ];
    let mut row = Dom::create_div().with_css("display: flex; flex-direction: row; gap: 12px;");
    for (colour, name) in swatches {
        row.add_child(
            Dom::create_div()
                .with_css(
                    format!(
                        "width: 120px; height: 80px; background: {colour}; color: #ffffff; \
                         padding: 8px;"
                    )
                    .as_str(),
                )
                .with_child(Dom::create_span_with_text(name)),
        );
    }
    body.add_child(row);
    for (heading, paragraphs) in &SAMPLE_PARTS {
        body.add_child(Dom::create_h2_with_text(*heading));
        for paragraph in paragraphs {
            body.add_child(Dom::create_p_with_text(*paragraph));
        }
    }
    let bytes = Pdf::create()
        .from_dom(body, SAMPLE_PAGE_PX.0, SAMPLE_PAGE_PX.1)
        .as_ref()
        .to_vec();
    if bytes.is_empty() {
        Err("azul's PDF writer made no bytes (a build without the `pdf` feature?)".to_string())
    } else {
        Ok(bytes)
    }
}
