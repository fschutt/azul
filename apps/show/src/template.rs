//! A template: a theme and the layouts as data. Where a layout puts its placeholders, where an
//! object that stands in the text of a role goes (its slot), the ground of the layout and the
//! fixed elements it carries (a logo, a footer) are a struct a person can write, ship and apply,
//! instead of the code of [`LayoutKind::placeholders`].
//!
//! - [`Template`]: the data. [`Template::from_code`] makes it from the code's layouts, [`builtins`]
//!   makes the ones File > New offers (Office and the stone families of `themes.rs`).
//! - `.azshowtpl` ([`write_file`], [`read_file`]): the JSON with the pictures as base64, one file
//!   to put in a folder. A newer or foreign file is refused with its reason; what is too big or
//!   unsafe is left out and counted.
//! - [`Deck::apply_template`]: the deck takes the theme, keeps a copy of the layouts and puts every
//!   slide back on them. Structure, text, anchors, notes and the frames of pinned elements stay,
//!   everything derived is derived again.
//! - [`Deck::place_objects`]: an object anchored in the text and not pinned stands in the slot of
//!   its role; several in one slot stand side by side.
//!
//! Plain Rust (no azul types beyond the model), tested without a window.

use std::collections::BTreeMap;

use base64::{engine::general_purpose::STANDARD, Engine as _};
use serde::{Deserialize, Serialize};

use crate::{
    limits::{
        frame_value, MAX_FRAME, MAX_TEMPLATE_BYTES, MAX_TEMPLATE_FIXED, MAX_TEMPLATE_MEDIA,
        MAX_TEMPLATE_PICTURE_BYTES, MAX_TEMPLATE_SPECS, MAX_TEXT_SIZE, MAX_TITLE_CHARS, MIN_TEXT_SIZE,
    },
    md_dialect::{media_ref, MediaRef},
    model::{
        Align, Color, Deck, Element, ElementKind, Frame, ImageFit, LayoutKind, PlaceholderRole, PlaceholderSpec,
        SlideSize, Theme,
    },
    structure::main_role,
};

/// The `format` a template file names.
pub const TEMPLATE_FORMAT: &str = "azshow.template";
/// The newest version of the template file this app reads and the one it writes.
pub const TEMPLATE_VERSION: u32 = 1;
/// The extension of a template file.
pub const TEMPLATE_EXTENSION: &str = "azshowtpl";

/// The template a deck was made with, by id and name.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TemplateRef {
    pub id: String,
    pub name: String,
}

/// Where an object that stands in the text of `role` goes.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct ObjectSlot {
    pub role: PlaceholderRole,
    pub frame: Frame,
}

/// The ground of a layout.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum Ground {
    Solid { color: Color },
    Gradient { from: Color, to: Color },
    /// A picture of the template's `media`.
    Image { media: String, #[serde(default)] fit: ImageFit },
}

/// One layout of a template.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct LayoutSpec {
    pub layout: LayoutKind,
    pub placeholders: Vec<PlaceholderSpec>,
    #[serde(default)]
    pub object_slots: Vec<ObjectSlot>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ground: Option<Ground>,
    /// What every slide of the layout carries at a place of its own: a logo (a picture), a footer
    /// (a text), a slide number.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub fixed: Vec<Element>,
}

/// The middle of a text area, a third of its height: the slot an object gets in a placeholder.
fn slot_in(area: Frame) -> Frame {
    Frame::new(area.x + area.w * 0.1, area.y + area.h * 0.3, area.w * 0.8, area.h * 0.4)
}

/// Whether a role has a text area that holds objects (a title or a column heading is one line).
const fn holds_objects(role: PlaceholderRole) -> bool {
    matches!(role, PlaceholderRole::Body | PlaceholderRole::Body2 | PlaceholderRole::Subtitle)
}

impl LayoutSpec {
    /// The layout as the code makes it on `size`: its placeholders, and a slot in each of those
    /// that holds text of the body.
    #[must_use]
    pub fn of_code(layout: LayoutKind, size: SlideSize) -> Self {
        let placeholders = layout.placeholders(size);
        let object_slots = placeholders
            .iter()
            .filter(|p| holds_objects(p.role))
            .map(|p| ObjectSlot {
                role: p.role,
                frame: slot_in(p.frame),
            })
            .collect();
        Self {
            layout,
            placeholders,
            object_slots,
            ground: None,
            fixed: Vec::new(),
        }
    }
}

impl LayoutSpec {
    /// The picture keys of this layout: its ground and its fixed pictures.
    fn media_keys(&self, out: &mut Vec<String>) {
        let mut note = |key: &str| {
            if !key.is_empty() && !out.iter().any(|k| k == key) {
                out.push(key.to_string());
            }
        };
        if let Some(Ground::Image { media, .. }) = &self.ground {
            note(media);
        }
        for e in &self.fixed {
            if let ElementKind::Image { media, .. } = &e.kind {
                note(media);
            }
        }
    }

    /// The picture keys of this layout, each changed by `f`.
    fn rekey_media(&mut self, f: &dyn Fn(&str) -> String) {
        if let Some(Ground::Image { media, .. }) = &mut self.ground {
            *media = f(media);
        }
        for e in &mut self.fixed {
            if let ElementKind::Image { media, .. } = &mut e.kind {
                *media = f(media);
            }
        }
    }
}

/// The copy of a template's layouts a deck holds (a later change of the template does not change
/// a deck made with it, the rule `themes.rs` states for colours).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct DeckLayouts {
    /// The size the frames are for.
    pub size: SlideSize,
    pub layouts: Vec<LayoutSpec>,
}

impl DeckLayouts {
    #[must_use]
    pub fn layout(&self, layout: LayoutKind) -> Option<&LayoutSpec> {
        self.layouts.iter().find(|l| l.layout == layout)
    }

    /// The picture keys the layouts of the deck use (its grounds and its fixed pictures).
    #[must_use]
    pub fn media_keys(&self) -> Vec<String> {
        let mut out = Vec::new();
        for spec in &self.layouts {
            spec.media_keys(&mut out);
        }
        out
    }
}

/// A template.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Template {
    pub format: String,
    pub version: u32,
    /// The folder name under the templates folder.
    pub id: String,
    pub name: String,
    pub size: SlideSize,
    pub theme: Theme,
    /// One per [`LayoutKind`].
    pub layouts: Vec<LayoutSpec>,
}

/// The key a template's picture has in a deck's folder: `media/tpl-<template id>-<name>`, one plain name
/// (a template's own pictures may stand in a folder, and a deck's `media/` has none).
#[must_use]
pub fn deck_media_key(template_id: &str, key: &str) -> String {
    let name = key.strip_prefix("media/").unwrap_or(key);
    let flat: String = name
        .chars()
        .map(|c| if c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | '_') { c } else { '-' })
        .collect();
    format!("media/tpl-{template_id}-{flat}")
}

/// What reading a template left out or cut.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TemplateDiag {
    /// Layouts the file did not hold were made from the code's.
    LayoutsFilled(usize),
    /// Placeholders, slots and fixed elements past the caps, and fixed elements of a kind that
    /// cannot stand on every slide.
    PartsCut(usize),
    /// Pictures past the cap, too big, not base64, or with a path that leaves the folder.
    PicturesLeftOut(usize),
}

/// A template file read: the template, its pictures by key, and what was left out.
#[derive(Debug, Clone)]
pub struct TemplateFile {
    pub template: Template,
    pub media: BTreeMap<String, Vec<u8>>,
    pub diagnostics: Vec<TemplateDiag>,
}

/// `text` as a folder name: lower case letters, digits and single dashes.
#[must_use]
pub fn slug(text: &str) -> String {
    let mut out = String::new();
    for c in text.chars() {
        if c.is_ascii_alphanumeric() {
            out.push(c.to_ascii_lowercase());
        } else if !out.ends_with('-') && !out.is_empty() {
            out.push('-');
        }
    }
    while out.ends_with('-') {
        out.pop();
    }
    out.chars().take(MAX_TITLE_CHARS).collect()
}

impl Template {
    /// A template of the code's layouts on `size`.
    #[must_use]
    pub fn from_code(id: &str, name: &str, theme: Theme, size: SlideSize) -> Self {
        Self {
            format: TEMPLATE_FORMAT.to_string(),
            version: TEMPLATE_VERSION,
            id: id.to_string(),
            name: name.to_string(),
            size,
            theme,
            layouts: LayoutKind::ALL.iter().map(|l| LayoutSpec::of_code(*l, size)).collect(),
        }
    }

    #[must_use]
    pub fn layout(&self, layout: LayoutKind) -> Option<&LayoutSpec> {
        self.layouts.iter().find(|l| l.layout == layout)
    }

    /// The reference a deck keeps.
    #[must_use]
    pub fn reference(&self) -> TemplateRef {
        TemplateRef {
            id: self.id.clone(),
            name: self.name.clone(),
        }
    }

    /// Every picture the template names, by key: the grounds and the fixed pictures.
    #[must_use]
    pub fn media_keys(&self) -> Vec<String> {
        let mut out = Vec::new();
        for spec in &self.layouts {
            spec.media_keys(&mut out);
        }
        out
    }

    /// The template as a deck takes it: every picture key made a key of the deck's folder
    /// ([`deck_media_key`]). Returns it with the keys that changed, `(key in the template, key in the deck)`,
    /// so that the pictures are copied under their new names.
    #[must_use]
    pub fn for_deck(&self) -> (Template, Vec<(String, String)>) {
        let changed: Vec<(String, String)> = self
            .media_keys()
            .into_iter()
            .map(|key| {
                let new = deck_media_key(&self.id, &key);
                (key, new)
            })
            .collect();
        let mut copy = self.clone();
        let rename = |key: &str| {
            changed
                .iter()
                .find(|(old, _)| old == key)
                .map_or_else(|| key.to_string(), |(_, new)| new.clone())
        };
        for spec in &mut copy.layouts {
            spec.rekey_media(&rename);
        }
        (copy, changed)
    }

    /// The template as `template.json` (the pictures stay in the folder beside it).
    #[must_use]
    pub fn to_json(&self) -> String {
        serde_json::to_string_pretty(self).unwrap_or_default()
    }

    /// Reads `template.json`: refused when it is of another format or a newer version, else
    /// made safe ([`TemplateFile`] without pictures).
    pub fn from_json(text: &str) -> Result<TemplateFile, String> {
        if text.len() > MAX_TEMPLATE_BYTES {
            return Err(too_big(text.len()));
        }
        let value: serde_json::Value = serde_json::from_str(text).map_err(|e| format!("template.json: {e}"))?;
        parse(value, text.len())
    }

    /// Makes what a stranger wrote safe: ids and names, one layout of each kind, the caps on
    /// placeholders, slots and fixed elements, frames and sizes held to a sane range, no picture
    /// path that leaves the folder.
    fn make_safe(&mut self, diagnostics: &mut Vec<TemplateDiag>) {
        self.format = TEMPLATE_FORMAT.to_string();
        self.version = TEMPLATE_VERSION;
        let (id, name) = safe_ref(&self.id, &self.name);
        self.id = id;
        self.name = name;
        let given = core::mem::take(&mut self.layouts);
        let (layouts, counts) = safe_layouts(self.size, given);
        self.layouts = layouts;
        counts.push_to(diagnostics);
    }
}

/// What making layouts safe changed.
#[derive(Debug, Default, Clone, Copy)]
struct Counts {
    filled: usize,
    cut: usize,
    refused: usize,
}

impl Counts {
    fn push_to(self, diagnostics: &mut Vec<TemplateDiag>) {
        if self.filled > 0 {
            diagnostics.push(TemplateDiag::LayoutsFilled(self.filled));
        }
        if self.cut > 0 {
            diagnostics.push(TemplateDiag::PartsCut(self.cut));
        }
        if self.refused > 0 {
            diagnostics.push(TemplateDiag::PicturesLeftOut(self.refused));
        }
    }
}

/// A folder name and a name a person can read, from what a file says.
fn safe_ref(id: &str, name: &str) -> (String, String) {
    let name: String = name.trim().chars().take(MAX_TITLE_CHARS).collect();
    let id = slug(id);
    let id = if id.is_empty() { slug(&name) } else { id };
    let id = if id.is_empty() { String::from("template") } else { id };
    let name = if name.is_empty() { id.clone() } else { name };
    (id, name)
}

/// One safe layout of every kind: the given ones made safe, the missing ones from the code.
fn safe_layouts(size: SlideSize, given: Vec<LayoutSpec>) -> (Vec<LayoutSpec>, Counts) {
    let mut counts = Counts::default();
    let mut out: Vec<LayoutSpec> = Vec::with_capacity(LayoutKind::ALL.len());
    for kind in LayoutKind::ALL {
        match given.iter().find(|l| l.layout == kind) {
            Some(spec) => {
                let mut spec = spec.clone();
                safe_layout(&mut spec, &mut counts);
                out.push(spec);
            }
            None => {
                counts.filled += 1;
                out.push(LayoutSpec::of_code(kind, size));
            }
        }
    }
    (out, counts)
}

impl TemplateRef {
    /// A reference a deck file names, made safe.
    fn make_safe(&mut self) {
        let (id, name) = safe_ref(&self.id, &self.name);
        self.id = id;
        self.name = name;
    }
}

impl DeckLayouts {
    /// The copy of the layouts a deck file holds, made safe like a template file's (a deck file is
    /// what a stranger wrote too): every kind once, frames and sizes in range, no unsafe picture
    /// path.
    pub fn make_safe(&mut self) {
        let given = core::mem::take(&mut self.layouts);
        self.layouts = safe_layouts(self.size, given).0;
    }
}

impl Deck {
    /// What a deck file read says about its template, made safe (called by [`Deck::from_json`]).
    pub fn make_template_safe(&mut self) {
        if let Some(reference) = self.template.as_mut() {
            reference.make_safe();
        }
        if let Some(layouts) = self.layouts.as_mut() {
            layouts.make_safe();
        }
    }
}

fn safe_frame(f: Frame) -> Frame {
    Frame {
        x: frame_value(f.x),
        y: frame_value(f.y),
        w: frame_value(f.w).max(0.0),
        h: frame_value(f.h).max(0.0),
        rotation: frame_value(f.rotation),
    }
}

/// The key of a picture when it is a path beside the file.
fn safe_key(key: &str) -> Option<String> {
    match media_ref(key) {
        MediaRef::Local(key) => Some(key),
        _ => None,
    }
}

fn safe_layout(spec: &mut LayoutSpec, counts: &mut Counts) {
    // placeholders: one per role, within the cap, with a size that can be read
    let mut placeholders: Vec<PlaceholderSpec> = Vec::new();
    for p in &spec.placeholders {
        if placeholders.iter().any(|q| q.role == p.role) || placeholders.len() >= MAX_TEMPLATE_SPECS {
            counts.cut += 1;
            continue;
        }
        let size = if p.size.is_finite() { p.size.clamp(MIN_TEXT_SIZE, MAX_TEXT_SIZE) } else { 36.0 };
        placeholders.push(PlaceholderSpec {
            frame: safe_frame(p.frame),
            size,
            ..*p
        });
    }
    spec.placeholders = placeholders;
    let mut slots: Vec<ObjectSlot> = Vec::new();
    for s in &spec.object_slots {
        if slots.iter().any(|q| q.role == s.role) || slots.len() >= MAX_TEMPLATE_SPECS {
            counts.cut += 1;
            continue;
        }
        slots.push(ObjectSlot {
            role: s.role,
            frame: safe_frame(s.frame),
        });
    }
    spec.object_slots = slots;
    spec.ground = match spec.ground.take() {
        Some(Ground::Image { media, fit }) => match safe_key(&media) {
            Some(media) => Some(Ground::Image { media, fit }),
            None => {
                counts.refused += 1;
                None
            }
        },
        other => other,
    };
    // fixed elements: pictures, texts and shapes, on no placeholder and no anchor
    let mut fixed: Vec<Element> = Vec::new();
    for e in &spec.fixed {
        let kind_ok = matches!(e.kind, ElementKind::Text { .. } | ElementKind::Shape { .. } | ElementKind::Image { .. });
        if !kind_ok || fixed.len() >= MAX_TEMPLATE_FIXED {
            counts.cut += 1;
            continue;
        }
        let mut e = e.clone();
        e.id = fixed.len() as u64 + 1;
        e.placeholder = None;
        e.anchor = None;
        e.pinned = false;
        e.animation = None;
        e.frame = safe_frame(e.frame);
        if let ElementKind::Image { media, .. } = &mut e.kind {
            match safe_key(media) {
                Some(key) => *media = key,
                None => {
                    counts.refused += 1;
                    continue;
                }
            }
        }
        fixed.push(e);
    }
    spec.fixed = fixed;
}

/// Checks the format and the version of a template file before its content is read (so a field this
/// app does not know never hides the reason), then reads the template and makes it safe.
fn parse(mut value: serde_json::Value, bytes: usize) -> Result<TemplateFile, String> {
    if bytes > MAX_TEMPLATE_BYTES {
        return Err(too_big(bytes));
    }
    match value.get("format").and_then(serde_json::Value::as_str) {
        Some(TEMPLATE_FORMAT) => {}
        Some(other) => return Err(format!("not a template file (format {other:?})")),
        None => return Err(String::from("not a template file (it names no format)")),
    }
    if let Some(version) = value.get("version").and_then(serde_json::Value::as_u64) {
        if version > u64::from(TEMPLATE_VERSION) {
            return Err(format!(
                "the template file is version {version}, this app reads up to version {TEMPLATE_VERSION}"
            ));
        }
    }
    let media_value = value.as_object_mut().and_then(|m| m.remove("media"));
    let mut template: Template = serde_json::from_value(value).map_err(|e| format!("template: {e}"))?;
    let mut diagnostics = Vec::new();
    template.make_safe(&mut diagnostics);
    let mut media = BTreeMap::new();
    let mut left_out = 0usize;
    if let Some(serde_json::Value::Object(map)) = media_value {
        for (key, text) in map {
            let bytes = text.as_str().and_then(|t| STANDARD.decode(t.trim()).ok());
            match (safe_key(&key), bytes) {
                (Some(key), Some(bytes))
                    if bytes.len() <= MAX_TEMPLATE_PICTURE_BYTES && media.len() < MAX_TEMPLATE_MEDIA =>
                {
                    media.insert(key, bytes);
                }
                _ => left_out += 1,
            }
        }
    }
    if left_out > 0 {
        match diagnostics.iter_mut().find_map(|d| match d {
            TemplateDiag::PicturesLeftOut(n) => Some(n),
            _ => None,
        }) {
            Some(n) => *n += left_out,
            None => diagnostics.push(TemplateDiag::PicturesLeftOut(left_out)),
        }
    }
    Ok(TemplateFile {
        template,
        media,
        diagnostics,
    })
}

fn too_big(bytes: usize) -> String {
    format!(
        "a template file is at most {} MiB, this one has {} MiB",
        MAX_TEMPLATE_BYTES >> 20,
        bytes.div_ceil(1 << 20)
    )
}

/// Writes a template as one `.azshowtpl` file: the JSON, with the pictures by key as base64.
pub fn write_file(template: &Template, media: &BTreeMap<String, Vec<u8>>) -> Result<String, String> {
    if media.len() > MAX_TEMPLATE_MEDIA {
        return Err(format!("a template holds at most {MAX_TEMPLATE_MEDIA} pictures, this one has {}", media.len()));
    }
    if let Some((key, bytes)) = media.iter().find(|(_, b)| b.len() > MAX_TEMPLATE_PICTURE_BYTES) {
        return Err(format!(
            "a picture of a template is at most {} MiB, {key} has {} MiB",
            MAX_TEMPLATE_PICTURE_BYTES >> 20,
            bytes.len().div_ceil(1 << 20)
        ));
    }
    let mut value = serde_json::to_value(template).map_err(|e| format!("template: {e}"))?;
    let pictures: serde_json::Map<String, serde_json::Value> = media
        .iter()
        .map(|(k, v)| (k.clone(), serde_json::Value::String(STANDARD.encode(v))))
        .collect();
    if let Some(map) = value.as_object_mut() {
        map.insert(String::from("media"), serde_json::Value::Object(pictures));
    }
    let text = serde_json::to_string(&value).map_err(|e| format!("template: {e}"))?;
    if text.len() > MAX_TEMPLATE_BYTES {
        return Err(too_big(text.len()));
    }
    Ok(text)
}

/// Reads a `.azshowtpl` file. Nothing in it makes this panic; a file of another format or a newer
/// version, or one over the size cap, is refused with the reason.
pub fn read_file(text: &str) -> Result<TemplateFile, String> {
    if text.len() > MAX_TEMPLATE_BYTES {
        return Err(too_big(text.len()));
    }
    let value: serde_json::Value = serde_json::from_str(text).map_err(|e| format!("template file: {e}"))?;
    parse(value, text.len())
}

/// The templates File > New offers: Office, then each stone family in its colour variants, with the
/// first font scheme, on `size`.
#[must_use]
pub fn builtins(size: SlideSize) -> Vec<Template> {
    let mut out = Vec::new();
    for (index, name) in crate::themes::names().iter().enumerate() {
        let variants = if index == 0 { 1 } else { crate::themes::VARIANTS.len() };
        for variant in 0..variants {
            let theme = crate::themes::theme(index, variant, 0);
            if index == 0 {
                out.push(Template::from_code("office", "Office", theme, size));
            } else {
                let label = crate::themes::VARIANTS[variant];
                let id = format!("{}-{}", slug(name), slug(label));
                out.push(Template::from_code(&id, &format!("{name} {label}"), theme, size));
            }
        }
    }
    out
}

fn scale_frame(frame: Frame, from: SlideSize, to: SlideSize) -> Frame {
    if from == to {
        return frame;
    }
    let k = to.width() / from.width();
    Frame {
        x: frame.x * k,
        w: frame.w * k,
        ..frame
    }
}

impl Deck {
    /// The placeholders `layout` puts on a slide of this deck: the template's, scaled to the deck's
    /// size, else the code's.
    #[must_use]
    pub fn layout_specs(&self, layout: LayoutKind) -> Vec<PlaceholderSpec> {
        match self.layouts.as_ref().and_then(|d| d.layout(layout).map(|l| (d.size, l))) {
            Some((size, spec)) => spec
                .placeholders
                .iter()
                .map(|p| PlaceholderSpec {
                    frame: scale_frame(p.frame, size, self.size),
                    ..*p
                })
                .collect(),
            None => layout.placeholders(self.size),
        }
    }

    /// Where an object anchored in the text of `role` stands on a slide of `layout`: the slot of
    /// the role, else the slot of the layout's main text, else the middle of the text area.
    #[must_use]
    pub fn object_slot(&self, layout: LayoutKind, role: PlaceholderRole) -> Frame {
        let main = main_role(layout);
        if let Some((size, spec)) = self.layouts.as_ref().and_then(|d| d.layout(layout).map(|l| (d.size, l))) {
            let find = |r: PlaceholderRole| {
                spec.object_slots
                    .iter()
                    .find(|s| s.role == r)
                    .map(|s| scale_frame(s.frame, size, self.size))
            };
            if let Some(frame) = find(role).or_else(|| find(main)) {
                return frame;
            }
        }
        let specs = self.layout_specs(layout);
        let area = specs
            .iter()
            .find(|s| s.role == role && holds_objects(role))
            .or_else(|| specs.iter().find(|s| s.role == main))
            .map_or_else(|| Frame::new(120.0, 260.0, self.size.width() - 240.0, 740.0), |s| s.frame);
        slot_in(area)
    }

    /// Puts the objects of slide `index` that stand in the text and are not pinned into the slots of
    /// their roles, side by side when a role has several, in the order of the text.
    pub fn place_objects(&mut self, index: usize) {
        let Some(slide) = self.slides.get(index) else {
            return;
        };
        let layout = slide.layout;
        let mut groups: Vec<(PlaceholderRole, Vec<(usize, usize)>)> = Vec::new();
        for (i, e) in slide.elements.iter().enumerate() {
            if e.pinned || e.object_kind().is_none() {
                continue;
            }
            let Some(anchor) = e.anchor else {
                continue;
            };
            match groups.iter_mut().find(|(r, _)| *r == anchor.role) {
                Some((_, list)) => list.push((anchor.after_paragraph, i)),
                None => groups.push((anchor.role, vec![(anchor.after_paragraph, i)])),
            }
        }
        let mut moves: Vec<(usize, Frame)> = Vec::new();
        for (role, mut list) in groups {
            list.sort_unstable();
            let slot = self.object_slot(layout, role);
            let count = list.len();
            let gap = if count > 1 { (slot.w * 0.04).min(40.0) } else { 0.0 };
            let width = (slot.w - gap * (count as f32 - 1.0)) / count as f32;
            for (k, (_, i)) in list.into_iter().enumerate() {
                moves.push((
                    i,
                    Frame {
                        x: slot.x + k as f32 * (width + gap),
                        y: slot.y,
                        w: width.max(0.0),
                        h: slot.h,
                        rotation: 0.0,
                    },
                ));
            }
        }
        let slide = &mut self.slides[index];
        for (i, frame) in moves {
            let frame = Frame {
                x: frame.x.clamp(-MAX_FRAME, MAX_FRAME),
                ..frame
            };
            slide.elements[i].set_frame(frame);
        }
    }

    /// The layout `layout` of the deck's template, when the deck has one.
    #[must_use]
    pub fn layout_spec(&self, layout: LayoutKind) -> Option<&LayoutSpec> {
        self.layouts.as_ref().and_then(|d| d.layout(layout))
    }

    /// The ground the template gives slides of `layout` (a slide's own background wins over it).
    #[must_use]
    pub fn ground_of(&self, layout: LayoutKind) -> Option<&Ground> {
        self.layout_spec(layout).and_then(|l| l.ground.as_ref())
    }

    /// The fixed elements of `layout` on this deck's size: a logo, a footer. They are drawn on every
    /// slide of the layout, behind its own elements, and are no part of the slide.
    #[must_use]
    pub fn fixed_elements(&self, layout: LayoutKind) -> Vec<Element> {
        let Some(d) = self.layouts.as_ref() else {
            return Vec::new();
        };
        let Some(spec) = d.layout(layout) else {
            return Vec::new();
        };
        spec.fixed
            .iter()
            .map(|e| {
                let mut e = e.clone();
                e.frame = scale_frame(e.frame, d.size, self.size);
                e
            })
            .collect()
    }

    /// Takes a template: its theme, a copy of its layouts and its size (the frames of what is
    /// pinned or free scale with the width as `set_size` does); every slide goes back onto its
    /// layout, so structure, text, anchors, notes and the frames of pinned elements stay and the
    /// placeholders and the objects in the text are placed again.
    pub fn apply_template(&mut self, template: &Template) {
        // a paragraph keeps its bullet, and its alignment where it is not the one of the layout it stands on
        let own: Vec<Vec<(u64, Vec<(bool, Option<Align>)>)>> = self
            .slides
            .iter()
            .map(|slide| {
                let specs = self.layout_specs(slide.layout);
                let paragraphs = |e: &Element| {
                    let role = e.placeholder?;
                    let there = specs.iter().find(|s| s.role == role).map_or(Align::Left, |s| s.align);
                    let body = e.body().filter(|b| !b.is_empty())?;
                    Some((e.id, body.paragraphs.iter().map(|p| (p.bullet, (p.align != there).then_some(p.align))).collect()))
                };
                slide.elements.iter().filter_map(paragraphs).collect()
            })
            .collect();
        self.theme = template.theme.clone();
        if self.size != template.size {
            self.set_size(template.size);
        }
        self.template = Some(template.reference());
        self.layouts = Some(DeckLayouts {
            size: template.size,
            layouts: template.layouts.clone(),
        });
        for index in 0..self.slides.len() {
            let layout = self.slides[index].layout;
            self.apply_layout(index, layout);
            for (id, paragraphs) in own.get(index).into_iter().flatten() {
                let Some(body) = self.slides[index].element_mut(*id).and_then(Element::body_mut) else {
                    continue;
                };
                for (p, (bullet, align)) in body.paragraphs.iter_mut().zip(paragraphs) {
                    p.bullet = *bullet;
                    p.align = align.unwrap_or(p.align);
                }
            }
            self.place_objects(index);
        }
    }

    /// Lets go of the template: the deck keeps its theme and the placement of its slides, new
    /// slides and layout changes use the code's layouts again.
    pub fn forget_template(&mut self) {
        self.template = None;
        self.layouts = None;
    }
}

#[cfg(test)]
#[path = "template_test.rs"]
mod template_test;
