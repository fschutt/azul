//! Defines the core Document Object Model (DOM) structures.
//!
//! This module is responsible for representing the UI as a tree of nodes,
//! similar to the HTML DOM. It includes definitions for node types, event handling
//! and the main `Dom` and `CompactDom` structures.

#[cfg(not(feature = "std"))]
use alloc::string::ToString;
use alloc::{boxed::Box, collections::btree_map::BTreeMap, string::String, vec::Vec};
use core::{
    fmt,
    hash::{Hash, Hasher},
    iter::FromIterator,
    mem,
};

pub use azul_css::dynamic_selector::{CssPropertyWithConditions, CssPropertyWithConditionsVec};
use azul_css::{
    css::{BoxOrStatic, Css, NodeTypeTag},
    hash::GetHash,
    props::{
        basic::{FloatValue, FontRef},
        layout::{LayoutDisplay, LayoutFloat, LayoutPosition},
        property::CssProperty,
    },
    AzString, OptionString,
};

// Re-exported from a11y.rs and events.rs
pub use crate::a11y::*;
use crate::{
    callbacks::{
        CoreCallback, CoreCallbackData, CoreCallbackDataVec, CoreCallbackType,
        TransientContentCallback, VirtualViewCallback, VirtualViewCallbackType,
    },
    geom::LogicalPosition,
    id::{NodeDataContainer, NodeDataContainerRef, NodeDataContainerRefMut},
    menu::Menu,
    prop_cache::{CssPropertyCache, CssPropertyCachePtr},
    refany::{OptionRefAny, RefAny},
    resources::{
        image_ref_get_hash, CoreImageCallback, ImageMask, ImageRef, ImageRefHash, RendererResources,
    },
    styled_dom::{
        CompactDom, NodeHierarchyItemId, StyleFontFamilyHash, StyledDom, StyledNode,
        StyledNodeState,
    },
    window::OptionVirtualKeyCodeCombo,
};
pub use crate::{
    events::{
        ApplicationEventFilter, ComponentEventFilter, EventFilter, ExternalEventFilter,
        FocusEventFilter, HoverEventFilter, WindowEventFilter,
    },
    id::{Node, NodeHierarchy, NodeId},
};

/// Strongly-typed input element types for HTML `<input>` elements.
#[derive(Debug, Copy, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
#[repr(C)]
pub enum InputType {
    /// Text input (default)
    Text,
    /// Button
    Button,
    /// Checkbox
    Checkbox,
    /// Color picker
    Color,
    /// Date picker
    Date,
    /// Date and time picker
    Datetime,
    /// Date and time picker (local)
    DatetimeLocal,
    /// Email address input
    Email,
    /// File upload
    File,
    /// Hidden input
    Hidden,
    /// Image button
    Image,
    /// Month picker
    Month,
    /// Number input
    Number,
    /// Password input
    Password,
    /// Radio button
    Radio,
    /// Range slider
    Range,
    /// Reset button
    Reset,
    /// Search input
    Search,
    /// Submit button
    Submit,
    /// Telephone number input
    Tel,
    /// Time picker
    Time,
    /// URL input
    Url,
    /// Week picker
    Week,
}

impl InputType {
    /// Returns the HTML attribute value for this input type
    #[must_use]
    pub const fn as_str(&self) -> &'static str {
        match self {
            Self::Text => "text",
            Self::Button => "button",
            Self::Checkbox => "checkbox",
            Self::Color => "color",
            Self::Date => "date",
            Self::Datetime => "datetime",
            Self::DatetimeLocal => "datetime-local",
            Self::Email => "email",
            Self::File => "file",
            Self::Hidden => "hidden",
            Self::Image => "image",
            Self::Month => "month",
            Self::Number => "number",
            Self::Password => "password",
            Self::Radio => "radio",
            Self::Range => "range",
            Self::Reset => "reset",
            Self::Search => "search",
            Self::Submit => "submit",
            Self::Tel => "tel",
            Self::Time => "time",
            Self::Url => "url",
            Self::Week => "week",
        }
    }
}

/// 64-bit WebRender hit-test and scroll/clip item tag identifier.
// The tag a node is hit-tested by: made from the node's own place in its DOM
// (`CssPropertyCache::generate_tag_ids`: its index plus one; 0 is "no tag"), never from
// a counter - a counter made the tag numbers an artifact of allocation order, and the
// same UI rebuilt got other tags than the display list it reused.
#[derive(Debug, Copy, Clone, PartialEq, Eq, Ord, PartialOrd, Hash)]
#[repr(C)]
pub struct TagId {
    /// Raw 64-bit hit-test tag value.
    pub inner: u64,
}

impl ::core::fmt::Display for TagId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("TagId").field("inner", &self.inner).finish()
    }
}

impl_option!(
    TagId,
    OptionTagId,
    [Debug, Copy, Clone, PartialEq, Eq, Ord, PartialOrd, Hash]
);

impl TagId {
    #[must_use]
    pub const fn into_crate_internal(&self) -> Self {
        Self { inner: self.inner }
    }
    #[must_use]
    pub const fn from_crate_internal(t: Self) -> Self {
        t
    }
}

/// Same as the `TagId`, but only for scrollable nodes.
/// This provides a typed distinction for tags associated with scrolling containers.
#[derive(Copy, Clone, PartialEq, Eq, Hash, Ord, PartialOrd)]
#[repr(C)]
pub struct ScrollTagId {
    pub inner: TagId,
}

impl ::core::fmt::Display for ScrollTagId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("ScrollTagId")
            .field("inner", &self.inner)
            .finish()
    }
}

impl ::core::fmt::Debug for ScrollTagId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{self}")
    }
}

/// Orientation of a scrollbar.
#[derive(Debug, Copy, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
#[repr(C)]
pub enum ScrollbarOrientation {
    Horizontal,
    Vertical,
}

/// Calculated hash of a DOM node, used for identifying identical DOM
/// nodes across frames for efficient diffing and state preservation.
#[derive(Copy, Clone, Hash, PartialEq, Eq, Ord, PartialOrd)]
#[repr(C)]
pub struct DomNodeHash {
    pub inner: u64,
}

impl ::core::fmt::Debug for DomNodeHash {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "DomNodeHash({})", self.inner)
    }
}

/// List of core DOM node types built into `azul`. This enum defines the building blocks of the UI, similar to HTML tags.
#[derive(Debug, Clone, PartialEq, Hash, Eq, PartialOrd, Ord)]
#[repr(C, u8)]
pub enum NodeType {
    // Root and container elements
    /// Root HTML element.
    Html,
    /// Document head (metadata container).
    Head,
    /// Root element of the document body.
    Body,
    /// Generic block-level container.
    Div,
    /// Paragraph.
    P,
    /// Article content.
    Article,
    /// Section of a document.
    Section,
    /// Navigation links.
    Nav,
    /// Sidebar/tangential content.
    Aside,
    /// Header section.
    Header,
    /// Footer section.
    Footer,
    /// Main content.
    Main,
    /// Figure with optional caption.
    Figure,
    /// Caption for figure element.
    FigCaption,
    /// Headings.
    H1,
    /// Level-2 heading element (`<h2>`).
    H2,
    /// Level-3 heading element (`<h3>`).
    H3,
    /// Level-4 heading element (`<h4>`).
    H4,
    /// Level-5 heading element (`<h5>`).
    H5,
    /// Level-6 heading element (`<h6>`).
    H6,
    /// Line break.
    Br,
    /// Horizontal rule.
    Hr,
    /// Preformatted text.
    Pre,
    /// Block quote.
    BlockQuote,
    /// Address.
    Address,
    /// Details disclosure widget.
    Details,
    /// Summary for details element.
    Summary,
    /// Dialog box or window.
    Dialog,

    // List elements
    /// Unordered list.
    Ul,
    /// Ordered list.
    Ol,
    /// List item.
    Li,
    /// Definition list.
    Dl,
    /// Definition term.
    Dt,
    /// Definition description.
    Dd,
    /// Menu list.
    Menu,
    /// Menu item.
    MenuItem,
    /// Directory list (deprecated).
    Dir,

    // Table elements
    /// Table container.
    Table,
    /// Table caption.
    Caption,
    /// Table header.
    THead,
    /// Table body.
    TBody,
    /// Table footer.
    TFoot,
    /// Table row.
    Tr,
    /// Table header cell.
    Th,
    /// Table data cell.
    Td,
    /// Table column group.
    ColGroup,
    /// Table column.
    Col,

    // Form elements
    /// Form container.
    Form,
    /// Form fieldset.
    FieldSet,
    /// Fieldset legend.
    Legend,
    /// Label for form controls.
    Label,
    /// Input control.
    Input,
    /// Button control.
    Button,
    /// Select dropdown.
    Select,
    /// Option group.
    OptGroup,
    /// Select option.
    SelectOption,
    /// Multiline text input.
    TextArea,
    /// Form output element.
    Output,
    /// Progress indicator.
    Progress,
    /// Scalar measurement within a known range.
    Meter,
    /// List of predefined options for input.
    DataList,

    // Inline elements
    /// Generic inline container.
    Span,
    /// Anchor/hyperlink.
    A,
    /// Emphasized text.
    Em,
    /// Strongly emphasized text.
    Strong,
    /// Bold text (deprecated - use `Dom::create_strong()` for semantic importance).
    B,
    /// Italic text (deprecated - use `Dom::create_em()` for emphasis or `Dom::create_cite()` for
    /// citations).
    I,
    /// Underline text.
    U,
    /// Strikethrough text.
    S,
    /// Marked/highlighted text.
    Mark,
    /// Deleted text.
    Del,
    /// Inserted text.
    Ins,
    /// Code.
    Code,
    /// Sample output.
    Samp,
    /// Keyboard input.
    Kbd,
    /// Variable.
    Var,
    /// Citation.
    Cite,
    /// Defining instance of a term.
    Dfn,
    /// Abbreviation.
    Abbr,
    /// Acronym.
    Acronym,
    /// Inline quotation.
    Q,
    /// Date/time.
    Time,
    /// Subscript.
    Sub,
    /// Superscript.
    Sup,
    /// Small text (deprecated - use CSS `font-size` instead).
    Small,
    /// Big text (deprecated - use CSS `font-size` instead).
    Big,
    /// Bi-directional override.
    Bdo,
    /// Bi-directional isolate.
    Bdi,
    /// Word break opportunity.
    Wbr,
    /// Ruby annotation.
    Ruby,
    /// Ruby text.
    Rt,
    /// Ruby text container.
    Rtc,
    /// Ruby parenthesis.
    Rp,
    /// Machine-readable data.
    Data,

    // Embedded content
    /// Canvas for graphics.
    Canvas,
    /// Embedded object.
    Object,
    /// Embedded object parameter.
    Param,
    /// External resource embed.
    Embed,
    /// Audio content.
    Audio,
    /// Video content.
    Video,
    /// Media source.
    Source,
    /// Text track for media.
    Track,
    /// Image map.
    Map,
    /// Image map area.
    Area,
    // SVG elements — container
    /// SVG `<svg>` root graphics container.
    Svg,
    /// SVG `<g>` group element.
    SvgG,
    /// SVG `<defs>` - reusable definitions (not rendered directly).
    SvgDefs,
    /// SVG `<symbol>` - like defs but with its own viewBox.
    SvgSymbol,
    /// SVG `<use>` - references and instantiates a defs element.
    SvgUse,
    /// SVG `<switch>` - conditional processing.
    SvgSwitch,

    // SVG elements — shape
    /// SVG `<path>` element.
    SvgPath,
    /// SVG `<circle>` element.
    SvgCircle,
    /// SVG `<rect>` element.
    SvgRect,
    /// SVG `<ellipse>` element.
    SvgEllipse,
    /// SVG `<line>` element.
    SvgLine,
    /// SVG `<polygon>` element.
    SvgPolygon,
    /// SVG `<polyline>` element.
    SvgPolyline,

    // SVG elements — text
    /// SVG `<text>` element. Its characters are its `Text` children, as
    /// every element's are; its position, font and paint are its attributes.
    SvgText,
    /// SVG `<tspan>` element.
    SvgTspan,
    /// SVG `<textPath>` element.
    SvgTextPath,

    // SVG elements — paint servers
    /// SVG `<linearGradient>` element.
    SvgLinearGradient,
    /// SVG `<radialGradient>` element.
    SvgRadialGradient,
    /// SVG `<stop>` gradient stop element.
    SvgStop,
    /// SVG `<pattern>` element.
    SvgPattern,

    // SVG elements — clipping / masking
    /// SVG `<clipPath>` element.
    SvgClipPathElement,
    /// SVG `<mask>` element.
    SvgMask,

    // SVG elements — filter
    /// SVG `<filter>` container element.
    SvgFilter,
    /// SVG `<feBlend>`.
    SvgFeBlend,
    /// SVG `<feColorMatrix>`.
    SvgFeColorMatrix,
    /// SVG `<feComponentTransfer>`.
    SvgFeComponentTransfer,
    /// SVG `<feComposite>`.
    SvgFeComposite,
    /// SVG `<feConvolveMatrix>`.
    SvgFeConvolveMatrix,
    /// SVG `<feDiffuseLighting>`.
    SvgFeDiffuseLighting,
    /// SVG `<feDisplacementMap>`.
    SvgFeDisplacementMap,
    /// SVG `<feDistantLight>`.
    SvgFeDistantLight,
    /// SVG `<feDropShadow>`.
    SvgFeDropShadow,
    /// SVG `<feFlood>`.
    SvgFeFlood,
    /// SVG `<feFuncR>`.
    SvgFeFuncR,
    /// SVG `<feFuncG>`.
    SvgFeFuncG,
    /// SVG `<feFuncB>`.
    SvgFeFuncB,
    /// SVG `<feFuncA>`.
    SvgFeFuncA,
    /// SVG `<feGaussianBlur>`.
    SvgFeGaussianBlur,
    /// SVG `<feImage>`.
    SvgFeImage,
    /// SVG `<feMerge>`.
    SvgFeMerge,
    /// SVG `<feMergeNode>`.
    SvgFeMergeNode,
    /// SVG `<feMorphology>`.
    SvgFeMorphology,
    /// SVG `<feOffset>`.
    SvgFeOffset,
    /// SVG `<fePointLight>`.
    SvgFePointLight,
    /// SVG `<feSpecularLighting>`.
    SvgFeSpecularLighting,
    /// SVG `<feSpotLight>`.
    SvgFeSpotLight,
    /// SVG `<feTile>`.
    SvgFeTile,
    /// SVG `<feTurbulence>`.
    SvgFeTurbulence,

    // SVG elements — marker / image / foreign
    /// SVG `<marker>` element (not the CSS `::marker` pseudo-element).
    SvgMarker,
    /// SVG `<image>` element (embedded raster image in SVG).
    SvgImage(ImageRef),
    /// SVG `<foreignObject>` element.
    SvgForeignObject,

    // SVG elements — descriptive / structural
    /// SVG `<title>` element (distinct from HTML `<title>`).
    SvgTitle,
    /// SVG `<desc>` element.
    SvgDesc,
    /// SVG `<metadata>` element.
    SvgMetadata,
    /// SVG `<a>` hyperlink element (distinct from HTML `<a>`).
    SvgA,
    /// SVG `<view>` element.
    SvgView,
    /// SVG `<style>` element (distinct from HTML `<style>`).
    SvgStyle,
    /// SVG `<script>` element (distinct from HTML `<script>`).
    SvgScript,

    // SVG elements — animation
    /// SVG `<animate>` element.
    SvgAnimate,
    /// SVG `<animateMotion>` element.
    SvgAnimateMotion,
    /// SVG `<animateTransform>` element.
    SvgAnimateTransform,
    /// SVG `<set>` element.
    SvgSet,
    /// SVG `<mpath>` element.
    SvgMpath,

    // Metadata elements
    /// Document title.
    Title,
    /// Metadata.
    Meta,
    /// External resource link.
    Link,
    /// Embedded or referenced script.
    Script,
    /// Style information.
    Style,
    /// Base URL for relative URLs.
    Base,

    // Pseudo-elements (transformed into real elements)
    /// `::before` pseudo-element.
    Before,
    /// `::after` pseudo-element.
    After,
    /// `::marker` pseudo-element.
    Marker,
    /// `::placeholder` pseudo-element.
    Placeholder,

    // Special content types
    /// Text content, `::text`.
    /// Uses `BoxOrStatic` to keep `NodeType` small (~16B vs ~72B with inline `AzString`)
    /// and to allow static text references in the future.
    Text(BoxOrStatic<AzString>),
    /// Image element, `::image`.
    /// Uses `BoxOrStatic` to keep `NodeType` small.
    Image(BoxOrStatic<ImageRef>),
    /// `VirtualView` (embedded content) - payload stored in `NodeDataExt.virtual_view`
    VirtualView,
    /// `<transient-window>` - a popup that is a real OS window drawn from this
    /// node's subtree. Contributes nothing to layout while closed; when `open`
    /// the engine materialises the children as a window anchored to the PARENT.
    /// See `crate::transient`.
    TransientWindow(crate::transient::TransientWindowConfig),
    /// Icon element - resolved to actual content by `IconProvider`.
    /// The string is the icon name (e.g., "home", "settings", "search").
    /// Uses `BoxOrStatic` to keep `NodeType` small.
    Icon(BoxOrStatic<AzString>),
    /// Invisible probe node that signals "this subtree needs the user's
    /// GPS / network location". Zero-size in layout, skipped in the
    /// display list. The `GeolocationManager` walks the styled DOM for
    /// these at end-of-layout and starts / stops the matching native
    /// subscription.
    GeolocationProbe(crate::geolocation::GeolocationProbeConfig),
    /// the canonical page-break element: an empty block the UA styles with
    /// `break-before: page`. The pagination estimator and a screen DOM
    /// treat it identically; sibling margins collapse through it, so
    /// materializing an estimated break does not move content. XML tag:
    /// `<pagebreak/>`; constructor: `Dom::create_page_break`.
    PageBreak,
    /// `<webview src=..>` - a native web view embedded as a replaced
    /// element (300x150 unless sized), the page in the node's `src`
    /// attribute. It reports its navigations, loads and title to the app as
    /// `ComponentEventFilter::WebView*` events; there is no script bridge.
    /// The config rides inline like `TransientWindow`'s. See
    /// `crate::webview`; constructor: `Dom::create_webview`.
    WebView(crate::webview::WebViewConfig),
    /// `::footnote-call`: the mark left in the text where a footnote
    /// (`float: footnote`) was taken out of the flow. Generated content,
    /// made as the SIBLING before its footnote element
    /// (`crate::generated_content`). APPENDED at the end for ABI stability.
    FootnoteCall,
    /// `::footnote-marker`: the mark at the start of a footnote, its first
    /// child.
    FootnoteMarker,
}

/// Type alias: `BoxOrStatic<ImageRef>` - used by `NodeType::Image` for FFI monomorphization.
pub type BoxOrStaticImageRef = BoxOrStatic<ImageRef>;

impl_option!(
    NodeType,
    OptionNodeType,
    copy = false,
    [Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash]
);

impl NodeType {
    #[allow(clippy::too_many_lines)] // large but cohesive: single-purpose parser/builder/dispatch
                                     // (one branch per input variant)
    fn to_library_owned_nodetype(&self) -> Self {
        use self::NodeType::{
            Abbr, Acronym, Address, After, Area, Article, Aside, Audio, Base, Bdi, Bdo, Before,
            Big, BlockQuote, Body, Br, Button, Canvas, Caption, Cite, Code, Col, ColGroup, Data,
            DataList, Dd, Del, Details, Dfn, Dialog, Dir, Div, Dl, Dt, Em, Embed, FieldSet,
            FigCaption, Figure, Footer, Form, GeolocationProbe, Head, Header, Hr, Html, Icon,
            Image, Input, Ins, Kbd, Label, Legend, Li, Link, Main, Map, Mark, Marker, Menu,
            MenuItem, Meta, Meter, Nav, Object, Ol, OptGroup, Output, Param, Placeholder, Pre,
            Progress, Rp, Rt, Rtc, Ruby, Samp, Script, Section, Select, SelectOption, Small,
            Source, Span, Strong, Style, Sub, Summary, Sup, Svg, SvgA, SvgAnimate,
            SvgAnimateMotion, SvgAnimateTransform, SvgCircle, SvgClipPathElement, SvgDefs, SvgDesc,
            SvgEllipse, SvgFeBlend, SvgFeColorMatrix, SvgFeComponentTransfer, SvgFeComposite,
            SvgFeConvolveMatrix, SvgFeDiffuseLighting, SvgFeDisplacementMap, SvgFeDistantLight,
            SvgFeDropShadow, SvgFeFlood, SvgFeFuncA, SvgFeFuncB, SvgFeFuncG, SvgFeFuncR,
            SvgFeGaussianBlur, SvgFeImage, SvgFeMerge, SvgFeMergeNode, SvgFeMorphology,
            SvgFeOffset, SvgFePointLight, SvgFeSpecularLighting, SvgFeSpotLight, SvgFeTile,
            SvgFeTurbulence, SvgFilter, SvgForeignObject, SvgG, SvgImage, SvgLine,
            SvgLinearGradient, SvgMarker, SvgMask, SvgMetadata, SvgMpath, SvgPath, SvgPattern,
            SvgPolygon, SvgPolyline, SvgRadialGradient, SvgRect, SvgScript, SvgSet, SvgStop,
            SvgStyle, SvgSwitch, SvgSymbol, SvgText, SvgTextPath, SvgTitle, SvgTspan, SvgUse,
            SvgView, TBody, TFoot, THead, Table, Td, Text, TextArea, Th, Time, Title, Tr, Track,
            Ul, Var, Video, VirtualView, Wbr, A, B, H1, H2, H3, H4, H5, H6, I, P, Q, S, U,
        };
        match self {
            Html => Html,
            Head => Head,
            Body => Body,
            Div => Div,
            P => P,
            Article => Article,
            Section => Section,
            Nav => Nav,
            Aside => Aside,
            Header => Header,
            Footer => Footer,
            Main => Main,
            Figure => Figure,
            FigCaption => FigCaption,
            H1 => H1,
            H2 => H2,
            H3 => H3,
            H4 => H4,
            H5 => H5,
            H6 => H6,
            Br => Br,
            Hr => Hr,
            Pre => Pre,
            BlockQuote => BlockQuote,
            Address => Address,
            Details => Details,
            Summary => Summary,
            Dialog => Dialog,
            Ul => Ul,
            Ol => Ol,
            Li => Li,
            Dl => Dl,
            Dt => Dt,
            Dd => Dd,
            Menu => Menu,
            MenuItem => MenuItem,
            Dir => Dir,
            Table => Table,
            Caption => Caption,
            THead => THead,
            TBody => TBody,
            TFoot => TFoot,
            Tr => Tr,
            Th => Th,
            Td => Td,
            ColGroup => ColGroup,
            Col => Col,
            Form => Form,
            FieldSet => FieldSet,
            Legend => Legend,
            Label => Label,
            Input => Input,
            Button => Button,
            Select => Select,
            OptGroup => OptGroup,
            SelectOption => SelectOption,
            TextArea => TextArea,
            Output => Output,
            Progress => Progress,
            Meter => Meter,
            DataList => DataList,
            Span => Span,
            A => A,
            Em => Em,
            Strong => Strong,
            B => B,
            I => I,
            U => U,
            S => S,
            Mark => Mark,
            Del => Del,
            Ins => Ins,
            Code => Code,
            Samp => Samp,
            Kbd => Kbd,
            Var => Var,
            Cite => Cite,
            Dfn => Dfn,
            Abbr => Abbr,
            Acronym => Acronym,
            Q => Q,
            Time => Time,
            Sub => Sub,
            Sup => Sup,
            Small => Small,
            Big => Big,
            Bdo => Bdo,
            Bdi => Bdi,
            Wbr => Wbr,
            Ruby => Ruby,
            Rt => Rt,
            Rtc => Rtc,
            Rp => Rp,
            Data => Data,
            Canvas => Canvas,
            Object => Object,
            Param => Param,
            Embed => Embed,
            Audio => Audio,
            Video => Video,
            Source => Source,
            Track => Track,
            Map => Map,
            Area => Area,
            // SVG container
            Svg => Svg,
            SvgG => SvgG,
            SvgDefs => SvgDefs,
            SvgSymbol => SvgSymbol,
            SvgUse => SvgUse,
            SvgSwitch => SvgSwitch,
            // SVG shape
            SvgPath => SvgPath,
            SvgCircle => SvgCircle,
            SvgRect => SvgRect,
            SvgEllipse => SvgEllipse,
            SvgLine => SvgLine,
            SvgPolygon => SvgPolygon,
            SvgPolyline => SvgPolyline,
            // SVG text
            SvgText => SvgText,
            SvgTspan => SvgTspan,
            SvgTextPath => SvgTextPath,
            // SVG paint
            SvgLinearGradient => SvgLinearGradient,
            SvgRadialGradient => SvgRadialGradient,
            SvgStop => SvgStop,
            SvgPattern => SvgPattern,
            // SVG clip/mask
            SvgClipPathElement => SvgClipPathElement,
            SvgMask => SvgMask,
            // SVG filter
            SvgFilter => SvgFilter,
            SvgFeBlend => SvgFeBlend,
            SvgFeColorMatrix => SvgFeColorMatrix,
            SvgFeComponentTransfer => SvgFeComponentTransfer,
            SvgFeComposite => SvgFeComposite,
            SvgFeConvolveMatrix => SvgFeConvolveMatrix,
            SvgFeDiffuseLighting => SvgFeDiffuseLighting,
            SvgFeDisplacementMap => SvgFeDisplacementMap,
            SvgFeDistantLight => SvgFeDistantLight,
            SvgFeDropShadow => SvgFeDropShadow,
            SvgFeFlood => SvgFeFlood,
            SvgFeFuncR => SvgFeFuncR,
            SvgFeFuncG => SvgFeFuncG,
            SvgFeFuncB => SvgFeFuncB,
            SvgFeFuncA => SvgFeFuncA,
            SvgFeGaussianBlur => SvgFeGaussianBlur,
            SvgFeImage => SvgFeImage,
            SvgFeMerge => SvgFeMerge,
            SvgFeMergeNode => SvgFeMergeNode,
            SvgFeMorphology => SvgFeMorphology,
            SvgFeOffset => SvgFeOffset,
            SvgFePointLight => SvgFePointLight,
            SvgFeSpecularLighting => SvgFeSpecularLighting,
            SvgFeSpotLight => SvgFeSpotLight,
            SvgFeTile => SvgFeTile,
            SvgFeTurbulence => SvgFeTurbulence,
            // SVG marker/image/foreign
            SvgMarker => SvgMarker,
            SvgImage(i) => SvgImage(i.clone()),
            SvgForeignObject => SvgForeignObject,
            // SVG descriptive/structural
            SvgTitle => SvgTitle,
            SvgDesc => SvgDesc,
            SvgMetadata => SvgMetadata,
            SvgA => SvgA,
            SvgView => SvgView,
            SvgStyle => SvgStyle,
            SvgScript => SvgScript,
            // SVG animation
            SvgAnimate => SvgAnimate,
            SvgAnimateMotion => SvgAnimateMotion,
            SvgAnimateTransform => SvgAnimateTransform,
            SvgSet => SvgSet,
            SvgMpath => SvgMpath,
            // HTML metadata
            Title => Title,
            Meta => Meta,
            Link => Link,
            Script => Script,
            Style => Style,
            Base => Base,
            Before => Before,
            After => After,
            Marker => Marker,
            Placeholder => Placeholder,

            Text(s) => Text(BoxOrStatic::heap(s.clone_self())),
            Image(i) => Image(i.clone()),
            VirtualView => VirtualView,
            Self::TransientWindow(c) => Self::TransientWindow(*c),
            Icon(s) => Icon(BoxOrStatic::heap(s.clone_self())),
            GeolocationProbe(cfg) => GeolocationProbe(*cfg),
            Self::PageBreak => Self::PageBreak,
            Self::WebView(cfg) => Self::WebView(*cfg),
            Self::FootnoteCall => Self::FootnoteCall,
            Self::FootnoteMarker => Self::FootnoteMarker,
        }
    }

    #[must_use]
    pub fn format(&self) -> Option<String> {
        use self::NodeType::{GeolocationProbe, Icon, Image, Text, TransientWindow, VirtualView};
        match self {
            Text(s) => Some(format!("{s}")),
            Image(id) => Some(format!("image({id:?})")),
            VirtualView => Some("virtualized-view".to_string()),
            TransientWindow(c) => Some(format!("transient-window(open={})", c.open)),
            Icon(s) => Some(format!("icon({s})")),
            GeolocationProbe(cfg) => Some(format!(
                "geolocation-probe(hi={}, bg={}, max={}m, every={}ms)",
                cfg.high_accuracy, cfg.background, cfg.max_accuracy_m, cfg.min_interval_ms
            )),
            Self::WebView(cfg) => Some(format!("webview(storage={})", cfg.storage.as_str())),
            _ => None,
        }
    }

    /// Returns an owned copy of the string if this node is a text node, or `None` otherwise.
    ///
    /// # Returns
    ///
    /// `OptionString::Some(String)` when available, or `OptionString::None` if absent.
    #[must_use]
    pub fn get_text(&self) -> Option<AzString> {
        match self {
            Self::Text(s) => Some(s.as_ref().clone()),
            _ => None,
        }
    }

    /// Returns the `NodeTypeTag` for CSS selector matching.
    #[allow(clippy::too_many_lines)] // large but cohesive: single-purpose parser/builder/dispatch (one branch per input variant)
    #[must_use]
    pub const fn get_path(&self) -> NodeTypeTag {
        match self {
            Self::Html => NodeTypeTag::Html,
            Self::Head => NodeTypeTag::Head,
            Self::Body => NodeTypeTag::Body,
            Self::Div => NodeTypeTag::Div,
            Self::P => NodeTypeTag::P,
            Self::Article => NodeTypeTag::Article,
            Self::Section => NodeTypeTag::Section,
            Self::Nav => NodeTypeTag::Nav,
            Self::Aside => NodeTypeTag::Aside,
            Self::Header => NodeTypeTag::Header,
            Self::Footer => NodeTypeTag::Footer,
            Self::Main => NodeTypeTag::Main,
            Self::Figure => NodeTypeTag::Figure,
            Self::FigCaption => NodeTypeTag::FigCaption,
            Self::H1 => NodeTypeTag::H1,
            Self::H2 => NodeTypeTag::H2,
            Self::H3 => NodeTypeTag::H3,
            Self::H4 => NodeTypeTag::H4,
            Self::H5 => NodeTypeTag::H5,
            Self::H6 => NodeTypeTag::H6,
            Self::Br => NodeTypeTag::Br,
            Self::Hr => NodeTypeTag::Hr,
            Self::Pre => NodeTypeTag::Pre,
            Self::BlockQuote => NodeTypeTag::BlockQuote,
            Self::Address => NodeTypeTag::Address,
            Self::Details => NodeTypeTag::Details,
            Self::Summary => NodeTypeTag::Summary,
            Self::Dialog => NodeTypeTag::Dialog,
            Self::Ul => NodeTypeTag::Ul,
            Self::Ol => NodeTypeTag::Ol,
            Self::Li => NodeTypeTag::Li,
            Self::Dl => NodeTypeTag::Dl,
            Self::Dt => NodeTypeTag::Dt,
            Self::Dd => NodeTypeTag::Dd,
            Self::Menu => NodeTypeTag::Menu,
            Self::MenuItem => NodeTypeTag::MenuItem,
            Self::Dir => NodeTypeTag::Dir,
            Self::Table => NodeTypeTag::Table,
            Self::Caption => NodeTypeTag::Caption,
            Self::THead => NodeTypeTag::THead,
            Self::TBody => NodeTypeTag::TBody,
            Self::TFoot => NodeTypeTag::TFoot,
            Self::Tr => NodeTypeTag::Tr,
            Self::Th => NodeTypeTag::Th,
            Self::Td => NodeTypeTag::Td,
            Self::ColGroup => NodeTypeTag::ColGroup,
            Self::Col => NodeTypeTag::Col,
            Self::Form => NodeTypeTag::Form,
            Self::FieldSet => NodeTypeTag::FieldSet,
            Self::Legend => NodeTypeTag::Legend,
            Self::Label => NodeTypeTag::Label,
            Self::Input => NodeTypeTag::Input,
            Self::Button => NodeTypeTag::Button,
            Self::Select => NodeTypeTag::Select,
            Self::OptGroup => NodeTypeTag::OptGroup,
            Self::SelectOption => NodeTypeTag::SelectOption,
            Self::TextArea => NodeTypeTag::TextArea,
            Self::Output => NodeTypeTag::Output,
            Self::Progress => NodeTypeTag::Progress,
            Self::Meter => NodeTypeTag::Meter,
            Self::DataList => NodeTypeTag::DataList,
            Self::Span => NodeTypeTag::Span,
            Self::A => NodeTypeTag::A,
            Self::Em => NodeTypeTag::Em,
            Self::Strong => NodeTypeTag::Strong,
            Self::B => NodeTypeTag::B,
            Self::I => NodeTypeTag::I,
            Self::U => NodeTypeTag::U,
            Self::S => NodeTypeTag::S,
            Self::Mark => NodeTypeTag::Mark,
            Self::Del => NodeTypeTag::Del,
            Self::Ins => NodeTypeTag::Ins,
            Self::Code => NodeTypeTag::Code,
            Self::Samp => NodeTypeTag::Samp,
            Self::Kbd => NodeTypeTag::Kbd,
            Self::Var => NodeTypeTag::Var,
            Self::Cite => NodeTypeTag::Cite,
            Self::Dfn => NodeTypeTag::Dfn,
            Self::Abbr => NodeTypeTag::Abbr,
            Self::Acronym => NodeTypeTag::Acronym,
            Self::Q => NodeTypeTag::Q,
            Self::Time => NodeTypeTag::Time,
            Self::Sub => NodeTypeTag::Sub,
            Self::Sup => NodeTypeTag::Sup,
            Self::Small => NodeTypeTag::Small,
            Self::Big => NodeTypeTag::Big,
            Self::Bdo => NodeTypeTag::Bdo,
            Self::Bdi => NodeTypeTag::Bdi,
            Self::Wbr => NodeTypeTag::Wbr,
            Self::Ruby => NodeTypeTag::Ruby,
            Self::Rt => NodeTypeTag::Rt,
            Self::Rtc => NodeTypeTag::Rtc,
            Self::Rp => NodeTypeTag::Rp,
            Self::Data => NodeTypeTag::Data,
            Self::Canvas => NodeTypeTag::Canvas,
            Self::Object => NodeTypeTag::Object,
            Self::Param => NodeTypeTag::Param,
            Self::Embed => NodeTypeTag::Embed,
            Self::Audio => NodeTypeTag::Audio,
            Self::Video => NodeTypeTag::Video,
            Self::Source => NodeTypeTag::Source,
            Self::Track => NodeTypeTag::Track,
            Self::Map => NodeTypeTag::Map,
            Self::Area => NodeTypeTag::Area,
            // SVG — all variants map 1:1 to NodeTypeTag
            Self::Svg => NodeTypeTag::Svg,
            Self::SvgG => NodeTypeTag::SvgG,
            Self::SvgDefs => NodeTypeTag::SvgDefs,
            Self::SvgSymbol => NodeTypeTag::SvgSymbol,
            Self::SvgUse => NodeTypeTag::SvgUse,
            Self::SvgSwitch => NodeTypeTag::SvgSwitch,
            Self::SvgPath => NodeTypeTag::SvgPath,
            Self::SvgCircle => NodeTypeTag::SvgCircle,
            Self::SvgRect => NodeTypeTag::SvgRect,
            Self::SvgEllipse => NodeTypeTag::SvgEllipse,
            Self::SvgLine => NodeTypeTag::SvgLine,
            Self::SvgPolygon => NodeTypeTag::SvgPolygon,
            Self::SvgPolyline => NodeTypeTag::SvgPolyline,
            Self::SvgText => NodeTypeTag::SvgText,
            Self::SvgTspan => NodeTypeTag::SvgTspan,
            Self::SvgTextPath => NodeTypeTag::SvgTextPath,
            Self::SvgLinearGradient => NodeTypeTag::SvgLinearGradient,
            Self::SvgRadialGradient => NodeTypeTag::SvgRadialGradient,
            Self::SvgStop => NodeTypeTag::SvgStop,
            Self::SvgPattern => NodeTypeTag::SvgPattern,
            Self::SvgClipPathElement => NodeTypeTag::SvgClipPathElement,
            Self::SvgMask => NodeTypeTag::SvgMask,
            Self::SvgFilter => NodeTypeTag::SvgFilter,
            Self::SvgFeBlend => NodeTypeTag::SvgFeBlend,
            Self::SvgFeColorMatrix => NodeTypeTag::SvgFeColorMatrix,
            Self::SvgFeComponentTransfer => NodeTypeTag::SvgFeComponentTransfer,
            Self::SvgFeComposite => NodeTypeTag::SvgFeComposite,
            Self::SvgFeConvolveMatrix => NodeTypeTag::SvgFeConvolveMatrix,
            Self::SvgFeDiffuseLighting => NodeTypeTag::SvgFeDiffuseLighting,
            Self::SvgFeDisplacementMap => NodeTypeTag::SvgFeDisplacementMap,
            Self::SvgFeDistantLight => NodeTypeTag::SvgFeDistantLight,
            Self::SvgFeDropShadow => NodeTypeTag::SvgFeDropShadow,
            Self::SvgFeFlood => NodeTypeTag::SvgFeFlood,
            Self::SvgFeFuncR => NodeTypeTag::SvgFeFuncR,
            Self::SvgFeFuncG => NodeTypeTag::SvgFeFuncG,
            Self::SvgFeFuncB => NodeTypeTag::SvgFeFuncB,
            Self::SvgFeFuncA => NodeTypeTag::SvgFeFuncA,
            Self::SvgFeGaussianBlur => NodeTypeTag::SvgFeGaussianBlur,
            Self::SvgFeImage => NodeTypeTag::SvgFeImage,
            Self::SvgFeMerge => NodeTypeTag::SvgFeMerge,
            Self::SvgFeMergeNode => NodeTypeTag::SvgFeMergeNode,
            Self::SvgFeMorphology => NodeTypeTag::SvgFeMorphology,
            Self::SvgFeOffset => NodeTypeTag::SvgFeOffset,
            Self::SvgFePointLight => NodeTypeTag::SvgFePointLight,
            Self::SvgFeSpecularLighting => NodeTypeTag::SvgFeSpecularLighting,
            Self::SvgFeSpotLight => NodeTypeTag::SvgFeSpotLight,
            Self::SvgFeTile => NodeTypeTag::SvgFeTile,
            Self::SvgFeTurbulence => NodeTypeTag::SvgFeTurbulence,
            Self::SvgMarker => NodeTypeTag::SvgMarker,
            Self::SvgImage(_) => NodeTypeTag::SvgImage,
            Self::SvgForeignObject => NodeTypeTag::SvgForeignObject,
            Self::SvgTitle => NodeTypeTag::SvgTitle,
            Self::SvgDesc => NodeTypeTag::SvgDesc,
            Self::SvgMetadata => NodeTypeTag::SvgMetadata,
            Self::SvgA => NodeTypeTag::SvgA,
            Self::SvgView => NodeTypeTag::SvgView,
            Self::SvgStyle => NodeTypeTag::SvgStyle,
            Self::SvgScript => NodeTypeTag::SvgScript,
            Self::SvgAnimate => NodeTypeTag::SvgAnimate,
            Self::SvgAnimateMotion => NodeTypeTag::SvgAnimateMotion,
            Self::SvgAnimateTransform => NodeTypeTag::SvgAnimateTransform,
            Self::SvgSet => NodeTypeTag::SvgSet,
            Self::SvgMpath => NodeTypeTag::SvgMpath,
            // HTML metadata
            Self::Title => NodeTypeTag::Title,
            Self::Meta => NodeTypeTag::Meta,
            Self::Link => NodeTypeTag::Link,
            Self::Script => NodeTypeTag::Script,
            Self::Style => NodeTypeTag::Style,
            Self::Base => NodeTypeTag::Base,
            Self::Text(_) => NodeTypeTag::Text,
            Self::Image(_) => NodeTypeTag::Img,
            Self::VirtualView => NodeTypeTag::VirtualView,
            Self::TransientWindow(_) => NodeTypeTag::TransientWindow,
            Self::Icon(_) => NodeTypeTag::Icon,
            Self::GeolocationProbe(_) => NodeTypeTag::GeolocationProbe,
            Self::PageBreak => NodeTypeTag::PageBreak,
            Self::WebView(_) => NodeTypeTag::WebView,
            Self::Before => NodeTypeTag::Before,
            Self::After => NodeTypeTag::After,
            Self::Marker => NodeTypeTag::Marker,
            Self::Placeholder => NodeTypeTag::Placeholder,
            Self::FootnoteCall => NodeTypeTag::FootnoteCall,
            Self::FootnoteMarker => NodeTypeTag::FootnoteMarker,
        }
    }

    /// Returns whether this node type is a semantic HTML element that should
    /// automatically generate an accessibility tree node.
    ///
    /// These are elements with inherent semantic meaning that assistive
    /// technologies should be aware of, even without explicit ARIA attributes.
    #[must_use]
    pub const fn is_semantic_for_accessibility(&self) -> bool {
        matches!(
            self,
            Self::Button
                | Self::Input
                | Self::TextArea
                | Self::Select
                | Self::A
                | Self::H1
                | Self::H2
                | Self::H3
                | Self::H4
                | Self::H5
                | Self::H6
                | Self::Article
                | Self::Section
                | Self::Nav
                | Self::Main
                | Self::Header
                | Self::Footer
                | Self::Aside
        )
    }
}

/// Represents the CSS formatting context for an element
#[derive(Clone, Copy, PartialEq, Eq)]
// [g147f az-web-lift] `#[repr(C, u8)]` forces an explicit u8 discriminant at offset 0 instead of
// letting Rust niche-pack the other variants' discriminants into the payload variants'
// (Block{bool}/Float/OutOfFlow) invalid byte values. The remill lift mis-decodes that niche
// encoding: `Block` (byte 0/1) reads correctly but `Inline` (a niche value) reads as garbage →
// `match` falls to `_` → nested <div>text</div> dispatches to layout_bfc instead of layout_ifc and
// its text never lays out (g147 root cause). Same fix pattern as the text3 enums
// (InlineContent/LogicalItem/ShapedItem/FontStack/LayoutError). Harmless + correct for native.
#[repr(C, u8)]
// +spec:display-property:844893 - block-level box establishing a new formatting context (BFC)
// modeled here
pub enum FormattingContext {
    /// Block-level formatting context
    Block {
        /// Whether this element establishes a new block formatting context
        establishes_new_context: bool,
    },
    /// Inline-level formatting context
    Inline,
    /// Inline-block (participates in an IFC but creates a BFC)
    InlineBlock,
    /// Flex formatting context
    Flex,
    /// Float (left or right)
    Float(LayoutFloat),
    /// Absolutely positioned (out of flow)
    OutOfFlow(LayoutPosition),
    /// Table formatting context (container)
    Table,
    /// Table row group formatting context (thead, tbody, tfoot)
    TableRowGroup,
    /// Table row formatting context
    TableRow,
    /// Table cell formatting context (td, th)
    TableCell,
    /// Table column group formatting context
    TableColumnGroup,
    /// Table caption formatting context
    TableCaption,
    /// Grid formatting context
    Grid,
    /// display:contents - element generates no box, children promoted to parent
    Contents,
    /// No formatting context (display: none)
    None,
}

impl fmt::Debug for FormattingContext {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Block {
                establishes_new_context,
            } => write!(
                f,
                "Block {{ establishes_new_context: {establishes_new_context:?} }}"
            ),
            Self::Inline => write!(f, "Inline"),
            Self::InlineBlock => write!(f, "InlineBlock"),
            Self::Flex => write!(f, "Flex"),
            Self::Float(layout_float) => write!(f, "Float({layout_float:?})"),
            Self::OutOfFlow(layout_position) => {
                write!(f, "OutOfFlow({layout_position:?})")
            }
            Self::Grid => write!(f, "Grid"),
            Self::None => write!(f, "None"),
            Self::Table => write!(f, "Table"),
            Self::TableRowGroup => write!(f, "TableRowGroup"),
            Self::TableRow => write!(f, "TableRow"),
            Self::TableCell => write!(f, "TableCell"),
            Self::TableColumnGroup => write!(f, "TableColumnGroup"),
            Self::TableCaption => write!(f, "TableCaption"),
            Self::Contents => write!(f, "Contents"),
        }
    }
}

impl Default for FormattingContext {
    fn default() -> Self {
        Self::Block {
            establishes_new_context: false,
        }
    }
}

/// Defines the type of event that can trigger a callback action.
#[derive(Debug, Copy, Clone, PartialEq, Eq, Hash, PartialOrd, Ord)]
#[repr(C)]
pub enum On {
    /// Mouse cursor is hovering over the element.
    MouseOver,
    /// Mouse cursor is over the element and a button is pressed.
    ///
    /// NOT a click: a press is not an activation (the user can still release
    /// elsewhere, and it never fires for keyboard or assistive-technology
    /// activation). Use [`On::Click`] for "the user activated this".
    MouseDown,
    /// (Specialization of `MouseDown`). Fires only if the left mouse button
    /// has been pressed while cursor was over the element.
    LeftMouseDown,
    /// (Specialization of `MouseDown`). Fires only if the middle mouse button
    /// has been pressed while cursor was over the element.
    MiddleMouseDown,
    /// (Specialization of `MouseDown`). Fires only if the right mouse button
    /// has been pressed while cursor was over the element.
    RightMouseDown,
    /// The element was ACTIVATED: pressed and released on the same node (W3C
    /// `click`), or activated from the keyboard (Enter / Space on a focused
    /// element) or by an assistive technology's default action.
    ///
    /// THIS is what a "click handler" wants. `MouseUp` is the raw pointer
    /// release: it fires for any button, it fires when the press began
    /// elsewhere, and it never fires for a keyboard or screen-reader
    /// activation - which is why activation handlers written against it were
    /// unreachable from the keyboard (2026-09-01).
    Click,
    /// Mouse button has been released while cursor was over the element.
    MouseUp,
    /// (Specialization of `MouseUp`). Fires only if the left mouse button has
    /// been released while cursor was over the element.
    LeftMouseUp,
    /// (Specialization of `MouseUp`). Fires only if the middle mouse button has
    /// been released while cursor was over the element.
    MiddleMouseUp,
    /// (Specialization of `MouseUp`). Fires only if the right mouse button has
    /// been released while cursor was over the element.
    RightMouseUp,
    /// Mouse cursor has entered the element.
    MouseEnter,
    /// Mouse cursor has left the element.
    MouseLeave,
    /// Mousewheel / touchpad scrolling.
    Scroll,
    /// The window received a unicode character (also respects the system locale).
    /// Check `keyboard_state.current_char` to get the current pressed character.
    TextInput,
    /// A **virtual keycode** was pressed. Note: This is only the virtual keycode,
    /// not the actual char. If you want to get the character, use `TextInput` instead.
    /// A virtual key does not have to map to a printable character.
    ///
    /// You can get all currently pressed virtual keycodes in the
    /// `keyboard_state.current_virtual_keycodes` and / or just the last keycode in the
    /// `keyboard_state.latest_virtual_keycode`.
    VirtualKeyDown,
    /// A **virtual keycode** was release. See `VirtualKeyDown` for more info.
    VirtualKeyUp,
    /// A file has been dropped on the element.
    HoveredFile,
    /// A file is being hovered on the element.
    DroppedFile,
    /// A file was hovered, but has exited the window.
    HoveredFileCancelled,
    /// Equivalent to `onfocus`.
    FocusReceived,
    /// Equivalent to `onblur`.
    FocusLost,

    // Accessibility-specific events
    /// Default action triggered by screen reader (usually same as click/activate)
    Default,
    /// Element should collapse (e.g., accordion panel, tree node)
    Collapse,
    /// Element should expand (e.g., accordion panel, tree node)
    Expand,
    /// Increment value (e.g., number input, slider)
    Increment,
    /// Decrement value (e.g., number input, slider)
    Decrement,
    /// A structural document edit (split / merge / wrap / replace…) was
    /// recorded on (or under) this element and awaits the app's
    /// apply-and-ack (fires once per changeset; focus-scoped, bubbles to
    /// the contenteditable root). APPENDED at the enum tail for ABI
    /// stability.
    DocumentEdit,
    /// The focused editable's text was COMMITTED (typing, IME, deletion,
    /// paste, undo/redo) - the post-commit counterpart of `TextInput`, which
    /// fires before the pending insertion is applied. Read the committed
    /// text through `get_unsynced_text_edits`. APPENDED at the enum tail for
    /// ABI stability.
    TextChanged,
    /// Mouse cursor MOVED while over the element. APPENDED at the end.
    ///
    /// W3C `mousemove`. [`On::MouseOver`] is the ENTRY event; this is the
    /// one that fires continuously while the pointer travels across the
    /// element.
    MouseMove,
}

/// Contains the necessary information to render an embedded `VirtualView` node.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
#[repr(C)]
pub struct VirtualViewNode {
    /// The callback function that returns the DOM for the virtualized view's content.
    pub callback: VirtualViewCallback,
    /// The application data passed to the virtualized view's layout callback.
    pub refany: RefAny,
    /// The version of what the view shows, when the app states one
    /// ([`NodeData::set_virtual_view_version`]): a rebuild of the DOM around the view that
    /// hands in the same callback and the same version keeps the view as it is.
    pub version: Option<u64>,
}

impl crate::refany::RefAnyHolder for VirtualViewNode {
    fn for_each_refany(&mut self, visit: &mut dyn FnMut(&mut RefAny)) {
        visit(&mut self.refany);
    }
}

/// What builds the content of a `<transient-window>` node when the engine
/// shows the window (A3-solver-34): the callback and the data it is called
/// with. See [`NodeData::set_transient_content`].
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
#[repr(C)]
pub struct TransientContentNode {
    /// The callback that returns the window's content.
    pub callback: TransientContentCallback,
    /// The data the callback is called with.
    pub refany: RefAny,
}

impl crate::refany::RefAnyHolder for TransientContentNode {
    fn for_each_refany(&mut self, visit: &mut dyn FnMut(&mut RefAny)) {
        visit(&mut self.refany);
    }
}

/// A node holds its `RefAny`s in its fields, each reached through its row of
/// the table of a node's fields (`crate::layout_inputs::NodeField`).
impl crate::refany::RefAnyHolder for NodeData {
    fn for_each_refany(&mut self, visit: &mut dyn FnMut(&mut RefAny)) {
        for field in crate::layout_inputs::NodeField::ALL {
            field.for_each_refany(self, visit);
        }
    }
}

/// An enum that holds either a CSS ID or a class name as a string.
#[repr(C, u8)]
#[derive(Debug, Clone, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum IdOrClass {
    /// HTML `#id` attribute selector entry.
    Id(AzString),
    /// CSS `.class` attribute selector entry.
    Class(AzString),
}

impl_option!(
    IdOrClass,
    OptionIdOrClass,
    copy = false,
    [Debug, Clone, PartialEq, Eq, Hash, PartialOrd, Ord]
);

impl_vec!(
    IdOrClass,
    IdOrClassVec,
    IdOrClassVecDestructor,
    IdOrClassVecDestructorType,
    IdOrClassVecSlice,
    OptionIdOrClass
);
impl_vec_debug!(IdOrClass, IdOrClassVec);
impl_vec_partialord!(IdOrClass, IdOrClassVec);
impl_vec_ord!(IdOrClass, IdOrClassVec);
impl_vec_clone!(IdOrClass, IdOrClassVec, IdOrClassVecDestructor);
impl_vec_partialeq!(IdOrClass, IdOrClassVec);
impl_vec_eq!(IdOrClass, IdOrClassVec);
impl_vec_hash!(IdOrClass, IdOrClassVec);

impl IdOrClass {
    #[must_use]
    pub fn as_id(&self) -> Option<&str> {
        match self {
            Self::Id(s) => Some(s.as_str()),
            Self::Class(_) => None,
        }
    }
    #[must_use]
    pub fn as_class(&self) -> Option<&str> {
        match self {
            Self::Class(s) => Some(s.as_str()),
            Self::Id(_) => None,
        }
    }
}

/// Name-value pair for custom attributes (data-*, aria-*, etc.)
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
#[repr(C)]
pub struct AttributeNameValue {
    /// Attribute name (for example `"href"` or `"data-id"`).
    pub attr_name: AzString,
    /// Attribute string value.
    pub value: AzString,
}

/// Strongly-typed HTML attribute with type-safe values.
///
/// This enum provides a type-safe way to represent HTML attributes, ensuring that
/// values are validated at compile-time and properly converted to their string
/// representations at runtime.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
#[repr(C, u8)]
pub enum AttributeType {
    /// Element ID attribute (`id="..."`)
    Id(AzString),
    /// CSS class attribute (`class="..."`)
    Class(AzString),
    /// Accessible name/label (`aria-label="..."`)
    AriaLabel(AzString),
    /// Element that labels this one (`aria-labelledby="..."`)
    AriaLabelledBy(AzString),
    /// Element that describes this one (`aria-describedby="..."`)
    AriaDescribedBy(AzString),
    /// Role for accessibility (`role="..."`)
    AriaRole(AzString),
    /// Current state of an element (`aria-checked`, `aria-selected`, etc.)
    AriaState(AttributeNameValue),
    /// ARIA property (`aria-*`)
    AriaProperty(AttributeNameValue),

    /// Hyperlink target URL (`href="..."`)
    Href(AzString),
    /// Link relationship (`rel="..."`)
    Rel(AzString),
    /// Link target frame (`target="..."`)
    Target(AzString),

    /// Image source URL (`src="..."`)
    Src(AzString),
    /// Alternative text for images (`alt="..."`)
    Alt(AzString),
    /// Image title (tooltip) (`title="..."`)
    Title(AzString),

    /// Form input name (`name="..."`)
    Name(AzString),
    /// Form input value (`value="..."`)
    Value(AzString),
    /// Input type (`type="text|password|email|..."`)
    InputType(AzString),
    /// Placeholder text (`placeholder="..."`)
    Placeholder(AzString),
    /// Input is required (`required`)
    Required,
    /// Input is disabled (`disabled`)
    Disabled,
    /// Input is readonly (`readonly`)
    Readonly,
    /// Input is checked (checkbox/radio) (`checked`)
    CheckedTrue,
    /// Input is unchecked (checkbox/radio)
    CheckedFalse,
    /// Input is selected (option) (`selected`)
    Selected,
    /// Maximum value for number inputs (`max="..."`)
    Max(AzString),
    /// Minimum value for number inputs (`min="..."`)
    Min(AzString),
    /// Step value for number inputs (`step="..."`)
    Step(AzString),
    /// Input pattern for validation (`pattern="..."`)
    Pattern(AzString),
    /// Minimum length (`minlength="..."`)
    MinLength(i32),
    /// Maximum length (`maxlength="..."`)
    MaxLength(i32),
    /// Autocomplete behavior (`autocomplete="on|off|..."`)
    Autocomplete(AzString),

    /// Table header scope (`scope="row|col|rowgroup|colgroup"`)
    Scope(AzString),
    /// Number of columns to span (`colspan="..."`)
    ColSpan(i32),
    /// Number of rows to span (`rowspan="..."`)
    RowSpan(i32),

    /// Tab index for keyboard navigation (`tabindex="..."`)
    TabIndex(i32),
    /// Element can receive focus (`tabindex="0"` equivalent)
    Focusable,
    /// Take focus when this element mounts (`autofocus`): when the window
    /// first shows it, and when a rebuilt DOM adds it later (a dialog or an
    /// overview that opens takes the keyboard).
    ///
    /// HTML semantics: the first autofocus element in the document wins, and
    /// it is focused without showing a focus ring - the ring is for keyboard
    /// navigation (`:focus-visible`), and a form that opens with its first
    /// field ringed looks like the user pressed Tab when they did not.
    Autofocus,

    /// Language code (`lang="..."`)
    Lang(AzString),
    /// Text direction (`dir="ltr|rtl|auto"`)
    Dir(AzString),

    /// Content is editable (`contenteditable="true|false"`)
    ContentEditable(bool),
    /// Element is draggable (`draggable="true|false"`)
    Draggable(bool),
    /// Element is hidden (`hidden`)
    Hidden,
    /// Whether the window a `<transient-window>` opens has a title bar
    /// (`titlebar="true"` / `"false"`). Without it a popover has none and a
    /// dialog window (`anchor="dialog"`) has one.
    Titlebar(bool),

    /// Generic data attribute (`data-*="..."`)
    Data(AttributeNameValue),
    /// Generic custom attribute (for future extensibility)
    Custom(AttributeNameValue),
}

impl_option!(
    AttributeType,
    OptionAttributeType,
    copy = false,
    [Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash]
);

impl_vec!(
    AttributeType,
    AttributeTypeVec,
    AttributeTypeVecDestructor,
    AttributeTypeVecDestructorType,
    AttributeTypeVecSlice,
    OptionAttributeType
);
impl_vec_debug!(AttributeType, AttributeTypeVec);
impl_vec_partialord!(AttributeType, AttributeTypeVec);
impl_vec_ord!(AttributeType, AttributeTypeVec);
impl_vec_clone!(AttributeType, AttributeTypeVec, AttributeTypeVecDestructor);
impl_vec_partialeq!(AttributeType, AttributeTypeVec);
impl_vec_eq!(AttributeType, AttributeTypeVec);
impl_vec_hash!(AttributeType, AttributeTypeVec);

impl AttributeType {
    /// The attribute, its text read by the input rule if it is one a person reads.
    ///
    /// A label, an alternative text, a title, a placeholder and a value are shown and spoken,
    /// so they hold their characters as the input rule has them (`azul_css::input_chars`),
    /// as every text a node is given does; names, ids, links and numbers stay as they are.
    fn with_ruled_text(self) -> Self {
        use azul_css::input_chars::normalize_input_az_string as ruled;
        match self {
            Self::AriaLabel(text) => Self::AriaLabel(ruled(text)),
            Self::Alt(text) => Self::Alt(ruled(text)),
            Self::Title(text) => Self::Title(ruled(text)),
            Self::Placeholder(text) => Self::Placeholder(ruled(text)),
            Self::Value(text) => Self::Value(ruled(text)),
            other => other,
        }
    }

    /// Returns the id string if this is an `Id` attribute, `None` otherwise.
    #[must_use]
    pub fn as_id(&self) -> Option<&str> {
        match self {
            Self::Id(s) => Some(s.as_str()),
            _ => None,
        }
    }
    /// Returns the class string if this is a `Class` attribute, `None` otherwise.
    #[must_use]
    pub fn as_class(&self) -> Option<&str> {
        match self {
            Self::Class(s) => Some(s.as_str()),
            _ => None,
        }
    }
    /// Get the attribute name (e.g., "href", "aria-label", "data-foo")
    #[must_use]
    pub fn name(&self) -> &str {
        match self {
            Self::Id(_) => "id",
            Self::Class(_) => "class",
            Self::AriaLabel(_) => "aria-label",
            Self::AriaLabelledBy(_) => "aria-labelledby",
            Self::AriaDescribedBy(_) => "aria-describedby",
            Self::AriaRole(_) => "role",
            Self::AriaState(nv) | Self::AriaProperty(nv) | Self::Data(nv) | Self::Custom(nv) => {
                nv.attr_name.as_str()
            }
            Self::Href(_) => "href",
            Self::Rel(_) => "rel",
            Self::Target(_) => "target",
            Self::Src(_) => "src",
            Self::Alt(_) => "alt",
            Self::Title(_) => "title",
            Self::Name(_) => "name",
            Self::Value(_) => "value",
            Self::InputType(_) => "type",
            Self::Placeholder(_) => "placeholder",
            Self::Required => "required",
            Self::Disabled => "disabled",
            Self::Readonly => "readonly",
            Self::CheckedTrue | Self::CheckedFalse => "checked",
            Self::Selected => "selected",
            Self::Max(_) => "max",
            Self::Min(_) => "min",
            Self::Step(_) => "step",
            Self::Pattern(_) => "pattern",
            Self::MinLength(_) => "minlength",
            Self::MaxLength(_) => "maxlength",
            Self::Autocomplete(_) => "autocomplete",
            Self::Scope(_) => "scope",
            Self::ColSpan(_) => "colspan",
            Self::RowSpan(_) => "rowspan",
            Self::TabIndex(_) | Self::Focusable => "tabindex",
            Self::Autofocus => "autofocus",
            Self::Lang(_) => "lang",
            Self::Dir(_) => "dir",
            Self::ContentEditable(_) => "contenteditable",
            Self::Draggable(_) => "draggable",
            Self::Hidden => "hidden",
            Self::Titlebar(_) => "titlebar",
        }
    }

    /// Get the attribute value as a string
    #[must_use]
    pub fn value(&self) -> AzString {
        match self {
            Self::Id(v)
            | Self::Class(v)
            | Self::AriaLabel(v)
            | Self::AriaLabelledBy(v)
            | Self::AriaDescribedBy(v)
            | Self::AriaRole(v)
            | Self::Href(v)
            | Self::Rel(v)
            | Self::Target(v)
            | Self::Src(v)
            | Self::Alt(v)
            | Self::Title(v)
            | Self::Name(v)
            | Self::Value(v)
            | Self::InputType(v)
            | Self::Placeholder(v)
            | Self::Max(v)
            | Self::Min(v)
            | Self::Step(v)
            | Self::Pattern(v)
            | Self::Autocomplete(v)
            | Self::Scope(v)
            | Self::Lang(v)
            | Self::Dir(v) => v.clone(),

            Self::AriaState(nv) | Self::AriaProperty(nv) | Self::Data(nv) | Self::Custom(nv) => {
                nv.value.clone()
            }

            Self::MinLength(n)
            | Self::MaxLength(n)
            | Self::ColSpan(n)
            | Self::RowSpan(n)
            | Self::TabIndex(n) => n.to_string().into(),

            Self::Focusable => "0".into(),
            // Boolean attribute: present means true, as in HTML.
            Self::Autofocus => "true".into(),
            Self::ContentEditable(b) | Self::Draggable(b) | Self::Titlebar(b) => {
                if *b {
                    "true".into()
                } else {
                    "false".into()
                }
            }

            Self::Required
            | Self::Disabled
            | Self::Readonly
            | Self::CheckedTrue
            | Self::CheckedFalse
            | Self::Selected
            | Self::Hidden => "".into(), // Boolean attributes
        }
    }

    /// Check if this is a boolean attribute (present = true, absent = false)
    #[must_use]
    pub const fn is_boolean(&self) -> bool {
        matches!(
            self,
            Self::Required
                | Self::Disabled
                | Self::Readonly
                | Self::CheckedTrue
                | Self::CheckedFalse
                | Self::Selected
                | Self::Hidden
        )
    }
}

/// A strongly-typed argument for Fluent localization strings.
/// Supports standard pluralization and interpolation formatting.
#[repr(C, u8)]
#[derive(Debug, Clone, PartialEq)]
#[allow(variant_size_differences)]
pub enum FluentArg {
    /// UTF-8 string argument passed to Fluent message formatting.
    String(AzString),
    /// Signed 32-bit integer argument passed to Fluent number/plural rules.
    I32(i32),
    /// 32-bit floating-point argument passed to Fluent number formatting.
    F32(f32),
}

/// One named argument of a Fluent message: `key` is the `$variable` name
/// the `.ftl` pattern refers to, without the `$`.
#[repr(C)]
#[derive(Debug, Clone, PartialEq)]
pub struct FluentArgKV {
    /// Placeholder variable name referenced inside the Fluent message template.
    pub key: AzString,
    /// Typed argument value substituted for `key` during localization.
    pub value: FluentArg,
}

azul_css::impl_option!(
    FluentArgKV,
    OptionFluentArgKV,
    copy = false,
    [Debug, Clone, PartialEq]
);

azul_css::impl_vec!(
    FluentArgKV,
    FluentArgKVVec,
    FluentArgKVVecDestructor,
    FluentArgKVVecDestructorType,
    FluentArgKVVecSlice,
    OptionFluentArgKV
);
azul_css::impl_vec_debug!(FluentArgKV, FluentArgKVVec);
azul_css::impl_vec_clone!(FluentArgKV, FluentArgKVVec, FluentArgKVVecDestructor);
azul_css::impl_vec_partialeq!(FluentArgKV, FluentArgKVVec);

impl FluentArgKVVec {
    /// The Fluent arguments an XML element declares as
    /// `data-l10n-<name>="value"` attributes, in attribute order.
    ///
    /// `data-l10n` itself (the message key) is not an argument. A value that
    /// parses as `i32` becomes [`FluentArg::I32`], else a plain decimal
    /// (digits, sign, point - no `NaN`, `inf` or exponent, which
    /// `f32::from_str` would also accept) becomes [`FluentArg::F32`], else it
    /// stays a [`FluentArg::String`]. Shared by every XML-to-DOM builder, so
    /// the three of them cannot drift apart.
    pub fn from_l10n_attributes<'a, I>(attributes: I) -> Self
    where
        I: IntoIterator<Item = (&'a str, &'a str)>,
    {
        let mut args: Vec<FluentArgKV> = Vec::new();
        for (key, value) in attributes {
            let Some(arg_name) = key.strip_prefix("data-l10n-") else {
                continue;
            };
            let plain_decimal = value
                .bytes()
                .all(|b| b.is_ascii_digit() || matches!(b, b'.' | b'-' | b'+'));
            let value = value.parse::<i32>().map_or_else(
                |_| {
                    if let (true, Ok(f)) = (plain_decimal, value.parse::<f32>()) {
                        FluentArg::F32(f)
                    } else {
                        FluentArg::String(value.into())
                    }
                },
                FluentArg::I32,
            );
            args.push(FluentArgKV {
                key: arg_name.into(),
                value,
            });
        }
        Self::from_vec(args)
    }
}

/// Represents all data associated with a single DOM node, such as its type, classes, IDs, callbacks, and inline styles.
#[repr(C)]
#[derive(Debug)]
pub struct NodeData {
    /// `div`, `p`, `img`, etc.
    pub node_type: NodeType,
    /// Callbacks attached to this node:
    ///
    /// `On::Click` -> `Callback(my_button_click_handler)`
    pub callbacks: CoreCallbackDataVec,
    /// Inline style: a `Css` value that applies only to this node (implicit `:scope`).
    /// Each rule carries conditions (@media/@os/:hover/...) and declarations; rules
    /// produced by parsing inline strings are tagged `rule_priority::INLINE`, while
    /// widget defaults pushed via `with_css_props` keep the same INLINE priority so
    /// they override author CSS - preserving the cascade priority that the previous
    /// per-property `css_props` field had.
    pub style: azul_css::css::Css,
    /// Packed flags: `tab_index` + contenteditable + `is_anonymous`.
    pub flags: NodeFlags,
    /// Optional extra accessibility information about this DOM node (MSAA, AT-SPI, UA).
    /// 8 bytes (Option<Box<T>> is pointer-sized).
    pub accessibility: Option<Box<AccessibilityInfo>>,
    /// Stores "extra", not commonly used data of the node: clip-mask, menus, etc.
    ///
    /// SHOULD not EXPOSED IN the API - necessary to retroactively add functionality
    /// to the node without breaking the ABI.
    extra: Option<Box<NodeDataExt>>,
    /// Fluent arguments for localizable text nodes.
    pub fluent_args: Option<Box<FluentArgKVVec>>,
}

impl_option!(
    NodeData,
    OptionNodeData,
    copy = false,
    [Debug, PartialEq, Eq, PartialOrd, Ord]
);

// Manual equality/ordering (was derived) for ONE reason: an `extra` that is
// identity-empty - it exists only to carry a MARKER - must compare equal to
// no `extra` at all. Markers are minted fresh (UUID strings) every `layout()`
// and are excluded from node identity wholesale (USER ruling 2026-08-29); the
// `NodeDataExt` impls already skip the field, and this normalization covers
// the marked-vs-never-extended pair.
impl NodeData {
    /// `extra` as it counts toward IDENTITY: `None` when absent or when the
    /// ext carries nothing but a marker.
    fn identity_extra(&self) -> Option<&NodeDataExt> {
        self.extra.as_deref().filter(|e| !e.is_identity_empty())
    }

    /// The node's rarely used fields, `None` when it has none: what the
    /// table of a node's fields reads them through
    /// (`crate::layout_inputs::NodeField`).
    pub(crate) fn extra_fields(&self) -> Option<&NodeDataExt> {
        self.extra.as_deref()
    }

    /// The node's rarely used fields, made when the first one is written.
    pub(crate) fn extra_fields_mut(&mut self) -> &mut NodeDataExt {
        self.extra
            .get_or_insert_with(|| Box::new(NodeDataExt::default()))
    }

    /// The node's rarely used fields to change, `None` when it has none.
    pub(crate) fn existing_extra_fields_mut(&mut self) -> Option<&mut NodeDataExt> {
        self.extra.as_deref_mut()
    }
}
/// The double-drop guard. `NodeData` owns two `Box`es (`accessibility`,
/// `extra`); the codegen FFI mirror (`AzNodeData`) is dropped by
/// `drop_in_place` of this type FIRST and then by Rust's drop glue for its
/// own fields when it is embedded by value in another wrapper — the same
/// bytes twice. Taking each `Box` out before freeing it leaves `None`
/// behind, so the second drop finds nothing; the `Vec` / `String` fields
/// already gate themselves (`destructor == AlreadyDestroyed`).
impl Drop for NodeData {
    fn drop(&mut self) {
        drop(self.accessibility.take());
        drop(self.extra.take());
        drop(self.fluent_args.take());
    }
}

impl PartialEq for NodeData {
    fn eq(&self, other: &Self) -> bool {
        self.node_type == other.node_type
            && self.callbacks == other.callbacks
            && self.style == other.style
            && self.flags == other.flags
            && self.accessibility == other.accessibility
            && self.identity_extra() == other.identity_extra()
    }
}
impl Eq for NodeData {}
impl PartialOrd for NodeData {
    fn partial_cmp(&self, other: &Self) -> Option<core::cmp::Ordering> {
        Some(self.cmp(other))
    }
}
impl Ord for NodeData {
    fn cmp(&self, other: &Self) -> core::cmp::Ordering {
        (
            &self.node_type,
            &self.callbacks,
            &self.style,
            &self.flags,
            &self.accessibility,
            self.identity_extra(),
        )
            .cmp(&(
                &other.node_type,
                &other.callbacks,
                &other.style,
                &other.flags,
                &other.accessibility,
                other.identity_extra(),
            ))
    }
}

impl Hash for NodeData {
    fn hash<H: Hasher>(&self, state: &mut H) {
        self.node_type.hash(state);
        self.attributes().as_ref().hash(state);
        self.flags.hash(state);

        // NOTE: callbacks are NOT hashed regularly, otherwise
        // they'd cause inconsistencies because of the scroll callback
        for callback in self.callbacks.as_ref() {
            callback.event.hash(state);
            callback.callback.hash(state);
            callback.refany.get_type_id().hash(state);
        }

        // Hash inline CSS properties (Static declarations only — same set the
        // legacy `css_props` field hashed). Conditions are intentionally
        // skipped to match the previous behaviour.
        //
        // WHICH properties the node declares, never in which ORDER: an
        // imperative patch (`upsert_inline_css_property`, what
        // `set_css_property` writes) moves its declaration to the end, and an
        // order-sensitive hash made the patched node differ from a fresh build
        // of the same widget - which then hashed exactly like an untouched
        // twin elsewhere in the document, and `reconcile_dom` gave the rebuilt
        // widget the twin's identity (AzWidgets: the clicked Switch matched a
        // settings switch 7400 px down, slid in from there and lost its tween
        // to it). A sum of per-property hashes is order-free and still counts
        // a property declared twice.
        let mut inline_sum: u64 = 0;
        let mut inline_count: u64 = 0;
        for (prop, _conds) in self.style.iter_inline_properties() {
            let mut one = crate::hash::DefaultHasher::new();
            mem::discriminant(prop).hash(&mut one);
            inline_sum = inline_sum.wrapping_add(one.finish());
            inline_count += 1;
        }
        inline_count.hash(state);
        inline_sum.hash(state);
        if let Some(ext) = self.extra.as_ref() {
            if let Some(ds) = ext.dataset.as_ref() {
                ds.hash(state);
            }
            if let Some(c) = ext.svg_data.as_ref() {
                c.hash(state);
            }
            if let Some(c) = ext.menu_bar.as_ref() {
                c.hash(state);
            }
            if let Some(c) = ext.context_menu.as_ref() {
                c.hash(state);
            }
            if let Some(vv) = ext.virtual_view.as_ref() {
                vv.hash(state);
            }
        }
    }
}

/// Tracks which component rendered a DOM subtree.
///
/// When a component's `render_fn` returns a `StyledDom`, the framework stamps the
/// root node(s) of the output with a `ComponentOrigin`. This enables:
/// - The debugger to show a "Component Tree" alongside the DOM tree
/// - Code generation roundtrips (rendered DOM → component invocations → code)
/// - Clicking a DOM node to navigate to the component that produced it
#[derive(Debug, Clone, PartialEq)]
pub struct ComponentOrigin {
    /// Qualified component name, e.g. "shadcn:card", "builtin:div"
    pub component_id: AzString,
    /// Snapshot of the data model at render time, stored as a JSON value.
    /// The debug server can inspect typed values; the frontend serializes
    /// them back to JSON for display and editing.
    pub data_model_json: crate::json::Json,
}

// Manual impls because Json contains f64 (no Eq/Ord/Hash derive),
// but we need them for NodeDataExt. We compare on the Display string.
impl Eq for ComponentOrigin {}

impl PartialOrd for ComponentOrigin {
    fn partial_cmp(&self, other: &Self) -> Option<core::cmp::Ordering> {
        Some(self.cmp(other))
    }
}

impl Ord for ComponentOrigin {
    fn cmp(&self, other: &Self) -> core::cmp::Ordering {
        self.component_id.cmp(&other.component_id).then_with(|| {
            let a = alloc::format!("{}", self.data_model_json);
            let b = alloc::format!("{}", other.data_model_json);
            a.cmp(&b)
        })
    }
}

impl Hash for ComponentOrigin {
    fn hash<H: Hasher>(&self, state: &mut H) {
        self.component_id.hash(state);
        alloc::format!("{}", self.data_model_json).hash(state);
    }
}

impl Default for ComponentOrigin {
    fn default() -> Self {
        Self {
            component_id: AzString::from_const_str(""),
            data_model_json: crate::json::Json::null(),
        }
    }
}

/// SVG-specific data stored on a DOM node.
///
/// Each SVG element type stores its parsed attribute data here.
/// Also used for raster image clip masks (legacy C API).
#[derive(Debug, Clone, PartialOrd)]
pub enum SvgNodeData {
    /// Raster R8 image clip mask (legacy C API for chart.c style manual masks).
    ImageClipMask(ImageMask),
    /// `<path d="...">` — resolved path geometry.
    Path(crate::svg::SvgMultiPolygon),
    /// `<circle cx="" cy="" r="">`.
    Circle { cx: f32, cy: f32, r: f32 },
    /// `<rect x="" y="" width="" height="" rx="" ry="">`.
    Rect {
        x: f32,
        y: f32,
        width: f32,
        height: f32,
        rx: f32,
        ry: f32,
    },
    /// `<ellipse cx="" cy="" rx="" ry="">`.
    Ellipse { cx: f32, cy: f32, rx: f32, ry: f32 },
    /// `<line x1="" y1="" x2="" y2="">`.
    Line { x1: f32, y1: f32, x2: f32, y2: f32 },
    /// `<polygon points="">` / `<polyline points="">` — parsed point list.
    PointsList {
        points: alloc::vec::Vec<azul_css::props::basic::SvgPoint>,
        closed: bool,
    },
    /// `<svg viewBox="" width="" height="">` — viewport attributes.
    ViewBox {
        min_x: f32,
        min_y: f32,
        width: f32,
        height: f32,
    },
    /// `<linearGradient>` attributes.
    LinearGradient { x1: f32, y1: f32, x2: f32, y2: f32 },
    /// `<radialGradient>` attributes.
    RadialGradient {
        cx: f32,
        cy: f32,
        r: f32,
        fx: f32,
        fy: f32,
    },
    /// `<stop offset="" stop-color="" stop-opacity="">`.
    GradientStop { offset: f32 },
    /// `<use href="" x="" y="">`.
    Use { href: AzString, x: f32, y: f32 },
    /// `<image href="" x="" y="" width="" height="">`.
    SvgImageData {
        href: AzString,
        x: f32,
        y: f32,
        width: f32,
        height: f32,
    },
}

// PartialEq compares f32 fields by BIT PATTERN (to_bits), mirroring the Hash impl
// below, so a NaN coordinate is equal to itself and Eq/Hash agree. A derived PartialEq
// used raw float `==` (NaN != NaN), breaking Eq's reflexivity for e.g. a NaN Rect —
// and NodeType embeds this type, so the break propagated.
impl PartialEq for SvgNodeData {
    #[allow(clippy::match_same_arms, clippy::similar_names, clippy::too_many_lines)] // SVG coord names (cx/cy/fx/fy, min_x/min_y) are domain-standard; one arm per variant
    fn eq(&self, other: &Self) -> bool {
        // f32 bit-equality (matches Hash's to_bits).
        const fn fb(a: f32, b: f32) -> bool {
            a.to_bits() == b.to_bits()
        }
        use self::SvgNodeData::{
            Circle, Ellipse, GradientStop, ImageClipMask, Line, LinearGradient, Path, PointsList,
            RadialGradient, Rect, SvgImageData, Use, ViewBox,
        };
        match (self, other) {
            (ImageClipMask(a), ImageClipMask(b)) => a == b,
            (Path(a), Path(b)) => {
                let ra = a.rings.as_ref();
                let rb = b.rings.as_ref();
                ra.len() == rb.len()
                    && ra.iter().zip(rb.iter()).all(|(x, y)| {
                        let ia = x.items.as_ref();
                        let ib = y.items.as_ref();
                        ia.len() == ib.len()
                            && ia
                                .iter()
                                .zip(ib.iter())
                                .all(|(p, q)| svg_path_element_bits_eq(p, q))
                    })
            }
            (
                Circle { cx, cy, r },
                Circle {
                    cx: cx2,
                    cy: cy2,
                    r: r2,
                },
            ) => fb(*cx, *cx2) && fb(*cy, *cy2) && fb(*r, *r2),
            (
                Rect {
                    x,
                    y,
                    width,
                    height,
                    rx,
                    ry,
                },
                Rect {
                    x: x2,
                    y: y2,
                    width: w2,
                    height: h2,
                    rx: rx2,
                    ry: ry2,
                },
            ) => {
                fb(*x, *x2)
                    && fb(*y, *y2)
                    && fb(*width, *w2)
                    && fb(*height, *h2)
                    && fb(*rx, *rx2)
                    && fb(*ry, *ry2)
            }
            (
                Ellipse { cx, cy, rx, ry },
                Ellipse {
                    cx: cx2,
                    cy: cy2,
                    rx: rx2,
                    ry: ry2,
                },
            ) => fb(*cx, *cx2) && fb(*cy, *cy2) && fb(*rx, *rx2) && fb(*ry, *ry2),
            (
                Line { x1, y1, x2, y2 },
                Line {
                    x1: a1,
                    y1: b1,
                    x2: a2,
                    y2: b2,
                },
            )
            | (
                LinearGradient { x1, y1, x2, y2 },
                LinearGradient {
                    x1: a1,
                    y1: b1,
                    x2: a2,
                    y2: b2,
                },
            ) => fb(*x1, *a1) && fb(*y1, *b1) && fb(*x2, *a2) && fb(*y2, *b2),
            (
                PointsList {
                    points: pa,
                    closed: ca,
                },
                PointsList {
                    points: pb,
                    closed: cb,
                },
            ) => {
                ca == cb
                    && pa.len() == pb.len()
                    && pa
                        .iter()
                        .zip(pb.iter())
                        .all(|(p, q)| fb(p.x, q.x) && fb(p.y, q.y))
            }
            (
                ViewBox {
                    min_x,
                    min_y,
                    width,
                    height,
                },
                ViewBox {
                    min_x: a,
                    min_y: b,
                    width: w,
                    height: h,
                },
            ) => fb(*min_x, *a) && fb(*min_y, *b) && fb(*width, *w) && fb(*height, *h),
            (
                RadialGradient { cx, cy, r, fx, fy },
                RadialGradient {
                    cx: cx2,
                    cy: cy2,
                    r: r2,
                    fx: fx2,
                    fy: fy2,
                },
            ) => fb(*cx, *cx2) && fb(*cy, *cy2) && fb(*r, *r2) && fb(*fx, *fx2) && fb(*fy, *fy2),
            (GradientStop { offset: a }, GradientStop { offset: b }) => fb(*a, *b),
            (
                Use { href, x, y },
                Use {
                    href: h2,
                    x: x2,
                    y: y2,
                },
            ) => href == h2 && fb(*x, *x2) && fb(*y, *y2),
            (
                SvgImageData {
                    href,
                    x,
                    y,
                    width,
                    height,
                },
                SvgImageData {
                    href: h2,
                    x: x2,
                    y: y2,
                    width: w2,
                    height: hh2,
                },
            ) => href == h2 && fb(*x, *x2) && fb(*y, *y2) && fb(*width, *w2) && fb(*height, *hh2),
            // Different variants are never equal.
            _ => false,
        }
    }
}

/// Bit-equality for two `SvgPathElement`s (matches the Hash impl's per-coordinate
/// `to_bits`), so NaN path coordinates are self-equal.
const fn svg_path_element_bits_eq(
    a: &crate::svg::SvgPathElement,
    b: &crate::svg::SvgPathElement,
) -> bool {
    use crate::svg::SvgPathElement::{CubicCurve, Line, QuadraticCurve};
    const fn pb(a: azul_css::props::basic::SvgPoint, b: azul_css::props::basic::SvgPoint) -> bool {
        a.x.to_bits() == b.x.to_bits() && a.y.to_bits() == b.y.to_bits()
    }
    match (a, b) {
        (Line(a), Line(b)) => pb(a.start, b.start) && pb(a.end, b.end),
        (QuadraticCurve(a), QuadraticCurve(b)) => {
            pb(a.start, b.start) && pb(a.ctrl, b.ctrl) && pb(a.end, b.end)
        }
        (CubicCurve(a), CubicCurve(b)) => {
            pb(a.start, b.start)
                && pb(a.ctrl_1, b.ctrl_1)
                && pb(a.ctrl_2, b.ctrl_2)
                && pb(a.end, b.end)
        }
        _ => false,
    }
}

impl Eq for SvgNodeData {}

// SvgNodeData contains f32 (svg coords) so Ord can't be derived; this Ord is
// defined *in terms of* the derived field-wise PartialOrd (unwrap_or Equal), so
// the two cannot disagree — the derive_ord_xor_partial_ord concern doesn't apply.
#[allow(clippy::derive_ord_xor_partial_ord)]
impl Ord for SvgNodeData {
    fn cmp(&self, other: &Self) -> core::cmp::Ordering {
        self.partial_cmp(other)
            .unwrap_or(core::cmp::Ordering::Equal)
    }
}

impl Hash for SvgNodeData {
    #[allow(clippy::too_many_lines)] // large but cohesive: one arm per variant
    fn hash<H: Hasher>(&self, state: &mut H) {
        mem::discriminant(self).hash(state);
        match self {
            Self::ImageClipMask(m) => m.hash(state),
            Self::Path(mp) => {
                for ring in mp.rings.as_ref() {
                    for item in ring.items.as_ref() {
                        match item {
                            crate::svg::SvgPathElement::Line(l) => {
                                0u8.hash(state);
                                l.start.x.to_bits().hash(state);
                                l.start.y.to_bits().hash(state);
                                l.end.x.to_bits().hash(state);
                                l.end.y.to_bits().hash(state);
                            }
                            crate::svg::SvgPathElement::QuadraticCurve(q) => {
                                1u8.hash(state);
                                q.start.x.to_bits().hash(state);
                                q.start.y.to_bits().hash(state);
                                q.ctrl.x.to_bits().hash(state);
                                q.ctrl.y.to_bits().hash(state);
                                q.end.x.to_bits().hash(state);
                                q.end.y.to_bits().hash(state);
                            }
                            crate::svg::SvgPathElement::CubicCurve(c) => {
                                2u8.hash(state);
                                c.start.x.to_bits().hash(state);
                                c.start.y.to_bits().hash(state);
                                c.ctrl_1.x.to_bits().hash(state);
                                c.ctrl_1.y.to_bits().hash(state);
                                c.ctrl_2.x.to_bits().hash(state);
                                c.ctrl_2.y.to_bits().hash(state);
                                c.end.x.to_bits().hash(state);
                                c.end.y.to_bits().hash(state);
                            }
                        }
                    }
                }
            }
            Self::Circle { cx, cy, r } => {
                cx.to_bits().hash(state);
                cy.to_bits().hash(state);
                r.to_bits().hash(state);
            }
            Self::Rect {
                x,
                y,
                width,
                height,
                rx,
                ry,
            } => {
                x.to_bits().hash(state);
                y.to_bits().hash(state);
                width.to_bits().hash(state);
                height.to_bits().hash(state);
                rx.to_bits().hash(state);
                ry.to_bits().hash(state);
            }
            Self::Ellipse { cx, cy, rx, ry } => {
                cx.to_bits().hash(state);
                cy.to_bits().hash(state);
                rx.to_bits().hash(state);
                ry.to_bits().hash(state);
            }
            // Line and LinearGradient share a { x1, y1, x2, y2 } shape and hash
            // identically (Eq still distinguishes the variants); fold the duplicate bodies.
            Self::Line { x1, y1, x2, y2 } | Self::LinearGradient { x1, y1, x2, y2 } => {
                x1.to_bits().hash(state);
                y1.to_bits().hash(state);
                x2.to_bits().hash(state);
                y2.to_bits().hash(state);
            }
            Self::PointsList { points, closed } => {
                for p in points {
                    p.x.to_bits().hash(state);
                    p.y.to_bits().hash(state);
                }
                closed.hash(state);
            }
            Self::ViewBox {
                min_x,
                min_y,
                width,
                height,
            } => {
                min_x.to_bits().hash(state);
                min_y.to_bits().hash(state);
                width.to_bits().hash(state);
                height.to_bits().hash(state);
            }
            Self::RadialGradient { cx, cy, r, fx, fy } => {
                cx.to_bits().hash(state);
                cy.to_bits().hash(state);
                r.to_bits().hash(state);
                fx.to_bits().hash(state);
                fy.to_bits().hash(state);
            }
            Self::GradientStop { offset } => {
                offset.to_bits().hash(state);
            }
            Self::Use { href, x, y } => {
                href.hash(state);
                x.to_bits().hash(state);
                y.to_bits().hash(state);
            }
            Self::SvgImageData {
                href,
                x,
                y,
                width,
                height,
            } => {
                href.hash(state);
                x.to_bits().hash(state);
                y.to_bits().hash(state);
                width.to_bits().hash(state);
                height.to_bits().hash(state);
            }
        }
    }
}

/// NOTE: NOT EXPOSED IN THE API! Stores extra,
/// not commonly used information for the `NodeData`.
/// This helps keep the primary `NodeData` struct smaller for common cases.
#[repr(C)]
#[derive(Debug, Default, Clone)]
pub struct NodeDataExt {
    /// Strongly-typed HTML attributes (aria-*, href, alt, etc.)
    /// IDs and classes are stored as `AttributeType::Id` and `AttributeType::Class` entries.
    /// Moved from `NodeData` to save 48B for the ~95% of nodes with no attributes.
    pub attributes: AttributeTypeVec,
    /// `VirtualView` callback data, only set when `node_type` == `NodeType::VirtualView`.
    pub virtual_view: Option<VirtualViewNode>,
    /// What builds the content of a `<transient-window>` node when the engine
    /// shows it ([`NodeData::set_transient_content`]).
    pub transient_content: Option<TransientContentNode>,
    /// `data-*` attributes for this node, useful to store UI-related data on the node itself.
    pub dataset: Option<RefAny>,
    /// SVG-specific data or raster clip mask for this DOM node.
    pub svg_data: Option<SvgNodeData>,
    /// Menu bar that should be displayed at the top of this nodes rect.
    pub menu_bar: Option<Box<Menu>>,
    /// Context menu that should be opened when the item is left-clicked.
    pub context_menu: Option<Box<Menu>>,
    /// Stable key for reconciliation. If provided, allows the framework to track
    /// this node across frames even if its position in the array changes.
    /// This is crucial for correct lifecycle events when lists are reordered.
    pub key: Option<u64>,
    /// App-chosen marker string, resolvable to this node's `(DomId, NodeId)`
    /// via `CallbackInfo::get_node_id_by_marker` - the clean way for one
    /// widget's callback to find another widget without knowing its
    /// internals. Unlike an `Id` attribute, a marker is invisible to CSS
    /// matching.
    pub marker: Option<AzString>,
    /// Callback to merge dataset state from a previous frame's node into the current node.
    /// This enables heavy resource preservation (video decoders, GL textures) across frames.
    pub dataset_merge_callback: Option<DatasetMergeCallback>,
    /// Tracks which component rendered this DOM subtree.
    /// Set by the framework during component rendering — the root node(s) of a
    /// component's output DOM get stamped with the component's qualified name.
    /// Enables the debugger to reconstruct the component invocation tree from the
    /// flat rendered DOM, and enables code generation roundtrips.
    pub component_origin: Option<ComponentOrigin>,
    /// COMPONENT-ATTACHED presence-animation functions, resolvable by NAME
    /// from this node's `-azul-animation-in` / `-azul-animation-out` (after
    /// stylesheet `@keyframes` — the web mechanism stays the only default
    /// name source). This replaced the global `AppConfig` registry (USER
    /// ruling 2026-08-17): a sidebar widget ships its fly-out next to its
    /// own DOM, not in app-global state.
    pub animation_callbacks: Vec<crate::resources::AnimationFunction>,
    /// The Fluent message key this (text) node was translated from. The
    /// translation pass replaces an `AzString::tr` key with its translation
    /// and records the key here, so a later locale change can translate the
    /// SAME node again in place, without rebuilding the DOM.
    pub l10n_key: Option<AzString>,
    /// The node is drawn as part of its parent, the way a browser draws a
    /// control's `::before` / `::after`: it takes the parent's `:hover`,
    /// `:active` and focus states whenever the parent's change (see
    /// `StyledDom::restyle_nodes_state`). Without it a decoration built as a
    /// child node (a tab's curved sides) keeps its resting face while the
    /// control it belongs to is pressed, because a press activates only the
    /// pressed node and its ancestors.
    pub part_of_parent: bool,
    /// The tree below this node in its FLAT form, on the root of a `Dom` a
    /// [`DomBuilder`] made (`builder::FlatDom`): the `Dom`'s `children` are
    /// empty and everything below the root is in here until something needs
    /// the tree (`Dom::expand_flat`). Never on a node of a styled DOM: every
    /// way to one expands it first.
    pub flat: Option<Box<FlatDom>>,
}

// The MARKER is EXCLUDED from equality, ordering and hashing (USER ruling
// 2026-08-29): markers are minted fresh - UUID strings - at every `layout()`
// and exist only to be RESOLVED back to a node, never to describe it. Two
// otherwise identical nodes must compare equal across rebuilds, or every
// marked node would look "changed" to the DOM diff on every frame, defeating
// reconciliation for exactly the widgets the fast path is for.
//
// `l10n_key` is excluded for a related reason: it only records where the
// node's text CAME from; the text itself (the translation) is the node's
// content and is compared as such.
impl NodeDataExt {
    /// Every field EXCEPT `marker` and `l10n_key`, as one comparable/hashable
    /// tuple - the single place that decides what "same ext" means.
    #[allow(clippy::type_complexity)]
    const fn cmp_key(
        &self,
    ) -> (
        &AttributeTypeVec,
        (&Option<VirtualViewNode>, &Option<TransientContentNode>),
        &Option<RefAny>,
        &Option<SvgNodeData>,
        &Option<Box<Menu>>,
        &Option<Box<Menu>>,
        &Option<u64>,
        &Option<DatasetMergeCallback>,
        &Option<ComponentOrigin>,
        &Vec<crate::resources::AnimationFunction>,
        bool,
        &Option<Box<FlatDom>>,
    ) {
        (
            &self.attributes,
            (&self.virtual_view, &self.transient_content),
            &self.dataset,
            &self.svg_data,
            &self.menu_bar,
            &self.context_menu,
            &self.key,
            &self.dataset_merge_callback,
            &self.component_origin,
            &self.animation_callbacks,
            self.part_of_parent,
            &self.flat,
        )
    }
}

impl NodeDataExt {
    /// `true` when every identity-relevant field (everything [`cmp_key`]
    /// (`Self::cmp_key`) compares, i.e. everything but the marker) is at its
    /// default - such an ext exists only to carry a marker, and
    /// `NodeData::identity_extra` treats it as absent.
    fn is_identity_empty(&self) -> bool {
        self.attributes.as_ref().is_empty()
            && self.virtual_view.is_none()
            && self.transient_content.is_none()
            && self.dataset.is_none()
            && self.svg_data.is_none()
            && self.menu_bar.is_none()
            && self.context_menu.is_none()
            && self.key.is_none()
            && self.dataset_merge_callback.is_none()
            && self.component_origin.is_none()
            && self.animation_callbacks.is_empty()
            && !self.part_of_parent
            && self.flat.is_none()
    }
}

impl PartialEq for NodeDataExt {
    fn eq(&self, other: &Self) -> bool {
        self.cmp_key() == other.cmp_key()
    }
}
impl Eq for NodeDataExt {}
impl PartialOrd for NodeDataExt {
    fn partial_cmp(&self, other: &Self) -> Option<core::cmp::Ordering> {
        Some(self.cmp(other))
    }
}
impl Ord for NodeDataExt {
    fn cmp(&self, other: &Self) -> core::cmp::Ordering {
        self.cmp_key().cmp(&other.cmp_key())
    }
}
impl Hash for NodeDataExt {
    fn hash<H: Hasher>(&self, state: &mut H) {
        self.cmp_key().hash(state);
    }
}

/// A callback function used to merge the state of an old dataset into a new one.
///
/// This enables components with heavy internal state (video players, WebGL contexts)
/// to preserve their resources across frames, while the DOM tree is recreated.
///
/// The callback receives both the old and new datasets as `RefAny` (cheap shallow clones)
/// and returns the dataset that should be used for the new node.
///
/// # Example
///
/// ```rust,ignore
/// fn merge_video_state(new_data: RefAny, old_data: RefAny) -> RefAny {
///  // Transfer heavy resources from old to new
///  if let (Some(mut new), Some(old)) = (
///  new_data.downcast_mut::<VideoState>(),
///  old_data.downcast_ref::<VideoState>()
///  ) {
///  new.decoder = old.decoder.take();
///  new.gl_texture = old.gl_texture.take();
///  }
///  new_data // Return the merged state
/// }
/// ```
#[derive(Clone, PartialEq, Eq, Hash, PartialOrd, Ord)]
#[repr(C)]
pub struct DatasetMergeCallback {
    /// The function pointer that performs the merge.
    /// Signature: `fn(new_data: RefAny, old_data: RefAny) -> RefAny`
    pub cb: DatasetMergeCallbackType,
    /// Optional callable for FFI language bindings (Python, etc.)
    /// When set, the FFI layer can invoke this instead of `cb`.
    pub callable: OptionRefAny,
}

impl fmt::Debug for DatasetMergeCallback {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("DatasetMergeCallback")
            .field("cb", &(self.cb as usize))
            .field("callable", &self.callable)
            .finish()
    }
}

/// Allow creating `DatasetMergeCallback` from a raw function pointer.
/// This enables the `Into<DatasetMergeCallback>` pattern for Python bindings.
impl From<DatasetMergeCallbackType> for DatasetMergeCallback {
    fn from(cb: DatasetMergeCallbackType) -> Self {
        Self {
            cb,
            callable: OptionRefAny::None,
        }
    }
}

impl DatasetMergeCallback {
    /// Build from a raw `DatasetMergeCallbackType` function pointer (callable =
    /// None). The concrete parameter is a coercion site, so callers can pass a
    /// bare `extern "C" fn` item without an `as DatasetMergeCallbackType` cast.
    #[must_use]
    pub fn from_ptr(cb: DatasetMergeCallbackType) -> Self {
        Self::from(cb)
    }
}

// Host-invoker plumbing (see core/src/host_invoker.rs). Without a host to ask,
// the fresh dataset wins - what a node without a merge callback does.
crate::impl_managed_callback! {
    wrapper:        DatasetMergeCallback,
    ctx_field:      callable,
    data:           new_data: RefAny,
    args:           [old_data: RefAny],
    return_ty:      RefAny,
    default_ret:    new_data.clone(),
    invoker_static: DATASET_MERGE_INVOKER,
    invoker_ty:     AzDatasetMergeCallbackInvoker,
    thunk_fn:       az_dataset_merge_callback_thunk,
    setter_fn:      AzApp_setDatasetMergeCallbackInvoker,
    from_handle_fn: AzDatasetMergeCallback_createFromHostHandle,
    from_handle_byref_fn: AzDatasetMergeCallback_createFromHostHandleByref,
}

impl_option!(
    DatasetMergeCallback,
    OptionDatasetMergeCallback,
    copy = false,
    [Debug, Clone]
);

/// Function pointer signature for merging preserved node `RefAny` dataset state across DOM reconciliation.
///
/// # Arguments
///
/// * New node's `RefAny` dataset built in the current frame (shallow clone).
/// * Previous node's `RefAny` dataset carried over from the prior frame (shallow clone).
///
/// # Returns
///
/// Merged `RefAny` dataset to store on the reconciled DOM node (for example retaining scroll offset or animation state from `old_data`).
pub type DatasetMergeCallbackType = extern "C" fn(RefAny, RefAny) -> RefAny;

impl Clone for NodeData {
    #[inline]
    fn clone(&self) -> Self {
        Self {
            node_type: self.node_type.to_library_owned_nodetype(),
            style: self.style.clone(),
            callbacks: self.callbacks.clone(),
            flags: self.flags,
            accessibility: self.accessibility.clone(),
            extra: self.extra.clone(),
            fluent_args: self.fluent_args.clone(),
        }
    }
}

// Clone, PartialEq, Eq, Hash, PartialOrd, Ord
impl_vec!(
    NodeData,
    NodeDataVec,
    NodeDataVecDestructor,
    NodeDataVecDestructorType,
    NodeDataVecSlice,
    OptionNodeData
);
impl_vec_clone!(NodeData, NodeDataVec, NodeDataVecDestructor);
impl_vec_mut!(NodeData, NodeDataVec);
impl_vec_debug!(NodeData, NodeDataVec);
impl_vec_partialord!(NodeData, NodeDataVec);
impl_vec_ord!(NodeData, NodeDataVec);
impl_vec_partialeq!(NodeData, NodeDataVec);
impl_vec_eq!(NodeData, NodeDataVec);
impl_vec_hash!(NodeData, NodeDataVec);

impl NodeDataVec {
    #[inline]
    #[must_use]
    pub fn as_container(&self) -> NodeDataContainerRef<'_, NodeData> {
        NodeDataContainerRef {
            internal: self.as_ref(),
        }
    }
    #[inline]
    pub fn as_container_mut(&mut self) -> NodeDataContainerRefMut<'_, NodeData> {
        NodeDataContainerRefMut {
            internal: self.as_mut(),
        }
    }
}

// SAFETY: All fields in NodeData are either Send (NodeType, NodeFlags,
// CssPropertyWithConditionsVec), Arc-wrapped (RefAny), or plain data (Box<AccessibilityInfo>,
// Box<NodeDataExt>). Function pointers (callbacks) are inherently Send. The RefAny uses atomic
// reference counting.
unsafe impl Send for NodeData {}

/// Determines the behavior of an element in sequential focus navigation
// (e.g., using the Tab key).
#[derive(Debug, Copy, Clone, PartialEq, Eq, Ord, PartialOrd, Hash)]
#[repr(C, u8)]
#[derive(Default)]
pub enum TabIndex {
    /// Participates in automatic sequential keyboard focus order (`tabindex = 0`).
    #[default]
    Auto,
    /// Overrides sequential focus order within the parent container using the given priority.
    OverrideInParent(u32),
    /// Elements can be focused in callbacks, but are not accessible via keyboard / tab navigation (-1).
    NoKeyboardFocus,
}

impl_option!(
    TabIndex,
    OptionTabIndex,
    [Debug, Copy, Clone, PartialEq, Eq, PartialOrd, Ord, Hash]
);

impl TabIndex {
    /// Returns the HTML-compatible number of the `tabindex` element.
    // const fn: TryFrom isn't const, and u32 -> isize is lossless on every
    // supported (>= 32-bit) target, so the `as` cast cannot actually wrap here.
    #[allow(clippy::cast_possible_wrap)]
    #[must_use]
    pub const fn get_index(&self) -> isize {
        use self::TabIndex::{Auto, NoKeyboardFocus, OverrideInParent};
        match self {
            Auto => 0,
            OverrideInParent(x) => *x as isize,
            NoKeyboardFocus => -1,
        }
    }
}

/// Packed representation of tab index + contenteditable flag.
///
/// Bit layout (32 bits):
///  [31] contenteditable flag (1 = true)
///  [30:29] `tab_index` variant:
///  00 = None (no tab index set)
///  01 = Auto
///  10 = `OverrideInParent` (value in bits [28:0])
///  11 = `NoKeyboardFocus`
///  [28] `is_anonymous` (1 = anonymous box for table layout)
///  [27:0] `OverrideInParent` value (max ~268 million)
#[repr(C)]
#[derive(Debug, Copy, Clone, PartialEq, Eq, PartialOrd, Ord, Hash, Default)]
pub struct NodeFlags {
    /// Packed 32-bit bitfield storing focusable/editable/tab-index flags for compact `NodeData` layout.
    pub inner: u32,
}

impl NodeFlags {
    const CONTENTEDITABLE_BIT: u32 = 1 << 31;
    const TAB_INDEX_MASK: u32 = 0b11 << 29;
    const ANONYMOUS_BIT: u32 = 1 << 28;
    const TAB_VALUE_MASK: u32 = (1 << 28) - 1;

    const TAB_NONE: u32 = 0b00 << 29;
    const TAB_AUTO: u32 = 0b01 << 29;
    const TAB_OVERRIDE: u32 = 0b10 << 29;
    const TAB_NO_KEYBOARD: u32 = 0b11 << 29;

    #[must_use]
    pub const fn new() -> Self {
        Self { inner: 0 }
    }

    #[must_use]
    pub const fn is_contenteditable(&self) -> bool {
        (self.inner & Self::CONTENTEDITABLE_BIT) != 0
    }

    #[must_use]
    pub const fn set_contenteditable(mut self, v: bool) -> Self {
        if v {
            self.inner |= Self::CONTENTEDITABLE_BIT;
        } else {
            self.inner &= !Self::CONTENTEDITABLE_BIT;
        }
        self
    }

    pub const fn set_contenteditable_mut(&mut self, v: bool) {
        if v {
            self.inner |= Self::CONTENTEDITABLE_BIT;
        } else {
            self.inner &= !Self::CONTENTEDITABLE_BIT;
        }
    }

    #[must_use]
    pub const fn get_tab_index(&self) -> Option<TabIndex> {
        match self.inner & Self::TAB_INDEX_MASK {
            x if x == Self::TAB_NONE => None,
            x if x == Self::TAB_AUTO => Some(TabIndex::Auto),
            x if x == Self::TAB_OVERRIDE => {
                let val = self.inner & Self::TAB_VALUE_MASK;
                Some(TabIndex::OverrideInParent(val))
            }
            x if x == Self::TAB_NO_KEYBOARD => Some(TabIndex::NoKeyboardFocus),
            _ => None,
        }
    }

    /// Returns whether this node is an anonymous box generated for table layout.
    #[must_use]
    pub const fn is_anonymous(&self) -> bool {
        (self.inner & Self::ANONYMOUS_BIT) != 0
    }

    pub const fn set_anonymous(&mut self, v: bool) {
        if v {
            self.inner |= Self::ANONYMOUS_BIT;
        } else {
            self.inner &= !Self::ANONYMOUS_BIT;
        }
    }

    pub const fn set_tab_index(&mut self, tab_index: Option<TabIndex>) {
        // Clear tab index bits (bits 29-30) and value bits (bits 0-27)
        // keep contenteditable bit (31) and anonymous bit (28)
        self.inner &= Self::CONTENTEDITABLE_BIT | Self::ANONYMOUS_BIT;
        match tab_index {
            None => { /* TAB_NONE = 0, already cleared */ }
            Some(TabIndex::Auto) => {
                self.inner |= Self::TAB_AUTO;
            }
            Some(TabIndex::OverrideInParent(val)) => {
                self.inner |= Self::TAB_OVERRIDE | (val & Self::TAB_VALUE_MASK);
            }
            Some(TabIndex::NoKeyboardFocus) => {
                self.inner |= Self::TAB_NO_KEYBOARD;
            }
        }
    }
}

impl Default for NodeData {
    fn default() -> Self {
        Self::create_node(NodeType::Div)
    }
}

impl fmt::Display for NodeData {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let html_type = self.node_type.get_path();
        let attributes_string = node_data_to_string(self);

        match self.node_type.format() {
            Some(content) => write!(f, "<{html_type}{attributes_string}>{content}</{html_type}>"),
            None => write!(f, "<{html_type}{attributes_string}/>"),
        }
    }
}

fn node_data_to_string(node_data: &NodeData) -> String {
    let mut id_string = String::new();
    let ids = node_data
        .attributes()
        .as_ref()
        .iter()
        .filter_map(|s| s.as_id())
        .collect::<Vec<_>>()
        .join(" ");

    if !ids.is_empty() {
        id_string = format!(" id=\"{ids}\" ");
    }

    let mut class_string = String::new();
    let classes = node_data
        .attributes()
        .as_ref()
        .iter()
        .filter_map(|s| s.as_class())
        .collect::<Vec<_>>()
        .join(" ");

    if !classes.is_empty() {
        class_string = format!(" class=\"{classes}\" ");
    }

    let tabindex_string = node_data
        .get_tab_index()
        .map_or_else(String::new, |tab_index| {
            format!(" tabindex=\"{}\" ", tab_index.get_index())
        });

    format!("{id_string}{class_string}{tabindex_string}")
}

/// `node_type`, a text with its characters as the input rule has them.
fn node_type_with_ruled_text(node_type: NodeType) -> NodeType {
    let ruled = match &node_type {
        NodeType::Text(text) => azul_css::input_chars::normalized_az_string(text.as_ref()),
        _ => None,
    };
    ruled.map_or(node_type, |text| NodeType::Text(BoxOrStatic::heap(text)))
}

/// `info`, the texts a screen reader speaks (the name, the value, the description) with their
/// characters as the input rule has them.
fn accessibility_info_with_ruled_text(mut info: AccessibilityInfo) -> AccessibilityInfo {
    for text in [
        &mut info.accessibility_name,
        &mut info.accessibility_value,
        &mut info.description,
    ] {
        if let OptionString::Some(text) = text {
            if let Some(ruled) = azul_css::input_chars::normalized_az_string(text) {
                *text = ruled;
            }
        }
    }
    info
}

impl NodeData {
    /// Creates an new, empty `NodeData` struct
    ///
    /// # Arguments
    ///
    /// * `node_type` - Node type parameter (`NodeType`, passed as `NodeType`).
    ///
    /// # Returns
    ///
    /// A newly constructed `NodeData` instance ready for configuration or use.
    #[inline]
    #[must_use]
    pub const fn create_node(node_type: NodeType) -> Self {
        Self {
            node_type,
            callbacks: CoreCallbackDataVec::from_const_slice(&[]),
            style: azul_css::css::Css {
                rules: azul_css::css::CssRuleBlockVec::from_const_slice(&[]),
                keyframes: azul_css::css::KeyframesVec::from_const_slice(&[]),
            },
            flags: NodeFlags::new(),
            accessibility: None,
            fluent_args: None,
            extra: None,
        }
    }

    /// Returns a reference to the node's attributes (from `NodeDataExt`).
    /// Returns an empty slice if no attributes have been set.
    #[inline]
    #[must_use]
    pub fn attributes(&self) -> &AttributeTypeVec {
        static EMPTY: AttributeTypeVec = AttributeTypeVec::from_const_slice(&[]);
        self.extra.as_ref().map_or(&EMPTY, |ext| &ext.attributes)
    }

    /// Returns an owned list of this node's attributes (`href`, `alt`, `data-*`, etc.).
    ///
    /// # Returns
    ///
    /// The requested attributes as `AttributeTypeVec` (passed as `AttributeTypeVec`).
    #[must_use]
    pub fn get_attributes(&self) -> AttributeTypeVec {
        self.attributes().clone()
    }

    /// Returns the string value of HTML attribute `name` (boolean flags return `"true"`, `contenteditable`/`tabindex` match HTML spelling), or `None` if absent.
    ///
    /// # Arguments
    ///
    /// * `name` - Identifier or symbolic name string (for example `"main"`).
    ///
    /// # Returns
    ///
    /// `OptionString::Some(String)` when available, or `OptionString::None` if absent.
    #[must_use]
    pub fn get_attribute(&self, name: &str) -> Option<AzString> {
        let number = |n: i32| -> AzString { n.to_string().into() };
        for attr in self.attributes().as_ref() {
            let found: Option<AzString> = match (name, attr) {
                ("id", AttributeType::Id(v))
                | ("class", AttributeType::Class(v))
                | ("aria-label", AttributeType::AriaLabel(v))
                | ("aria-labelledby", AttributeType::AriaLabelledBy(v))
                | ("aria-describedby", AttributeType::AriaDescribedBy(v))
                | ("role", AttributeType::AriaRole(v))
                | ("href", AttributeType::Href(v))
                | ("rel", AttributeType::Rel(v))
                | ("target", AttributeType::Target(v))
                | ("src", AttributeType::Src(v))
                | ("alt", AttributeType::Alt(v))
                | ("title", AttributeType::Title(v))
                | ("name", AttributeType::Name(v))
                | ("value", AttributeType::Value(v))
                | ("type", AttributeType::InputType(v))
                | ("placeholder", AttributeType::Placeholder(v))
                | ("max", AttributeType::Max(v))
                | ("min", AttributeType::Min(v))
                | ("step", AttributeType::Step(v))
                | ("pattern", AttributeType::Pattern(v))
                | ("autocomplete", AttributeType::Autocomplete(v))
                | ("scope", AttributeType::Scope(v))
                | ("lang", AttributeType::Lang(v))
                | ("dir", AttributeType::Dir(v)) => Some(v.clone()),
                ("required", AttributeType::Required)
                | ("disabled", AttributeType::Disabled)
                | ("readonly", AttributeType::Readonly)
                | ("checked", AttributeType::CheckedTrue)
                | ("selected", AttributeType::Selected)
                | ("hidden", AttributeType::Hidden)
                | ("focusable", AttributeType::Focusable)
                | ("autofocus", AttributeType::Autofocus) => Some(AzString::from_const_str("true")),
                ("checked", AttributeType::CheckedFalse) => Some(AzString::from_const_str("false")),
                ("minlength", AttributeType::MinLength(n))
                | ("maxlength", AttributeType::MaxLength(n))
                | ("colspan", AttributeType::ColSpan(n))
                | ("rowspan", AttributeType::RowSpan(n))
                | ("tabindex", AttributeType::TabIndex(n)) => Some(number(*n)),
                ("contenteditable", AttributeType::ContentEditable(b))
                | ("draggable", AttributeType::Draggable(b))
                | ("titlebar", AttributeType::Titlebar(b)) => Some(b.to_string().into()),
                // A data attribute keeps its whole name (`data-id`), as the
                // XML loaders and `AttributeType::name` spell it.
                (_, AttributeType::Data(nv) | AttributeType::Custom(nv))
                    if nv.attr_name.as_str() == name =>
                {
                    Some(nv.value.clone())
                }
                (_, AttributeType::AriaState(nv) | AttributeType::AriaProperty(nv))
                    if name.strip_prefix("aria-") == Some(nv.attr_name.as_str()) =>
                {
                    Some(nv.value.clone())
                }
                _ => None,
            };
            if found.is_some() {
                return found;
            }
        }
        // What the builder keeps as FLAGS (`Dom::with_contenteditable`,
        // `Dom::with_tab_index`, which every text field and keyboard stop
        // uses) answers too, as HTML spells it.
        match name {
            "contenteditable" if self.is_contenteditable() => Some(AzString::from_const_str("true")),
            "tabindex" => self.get_tab_index().map(|tab| match tab {
                TabIndex::Auto => AzString::from_const_str("0"),
                TabIndex::OverrideInParent(n) => n.to_string().into(),
                TabIndex::NoKeyboardFocus => AzString::from_const_str("-1"),
            }),
            _ => None,
        }
    }

    /// Returns a mutable reference to the node's attributes,
    /// lazily allocating `NodeDataExt` if needed.
    #[inline]
    pub fn attributes_mut(&mut self) -> &mut AttributeTypeVec {
        &mut self
            .extra
            .get_or_insert_with(|| Box::new(NodeDataExt::default()))
            .attributes
    }

    /// Sets the node's attributes, replacing any existing ones.
    ///
    /// The texts a person reads (a label, an alternative text, a title, a placeholder, a
    /// value) hold their characters as the input rule has them (`azul_css::input_chars`).
    #[inline]
    pub fn set_attributes(&mut self, attrs: AttributeTypeVec) {
        let attrs: Vec<AttributeType> = attrs
            .into_library_owned_vec()
            .into_iter()
            .map(AttributeType::with_ruled_text)
            .collect();
        self.extra
            .get_or_insert_with(|| Box::new(NodeDataExt::default()))
            .attributes = attrs.into();
    }

    /// Shorthand for `NodeData::create_node(NodeType::Body)`.
    ///
    /// # Returns
    ///
    /// A new `NodeData` instance initialized via `create_body` (for example `NodeData::create_body(...)`).
    #[inline]
    #[must_use]
    pub const fn create_body() -> Self {
        Self::create_node(NodeType::Body)
    }

    /// Shorthand for `NodeData::create_node(NodeType::Div)`.
    ///
    /// # Returns
    ///
    /// A new `NodeData` instance initialized via `create_div` (for example `NodeData::create_div(...)`).
    #[inline]
    #[must_use]
    pub const fn create_div() -> Self {
        Self::create_node(NodeType::Div)
    }

    /// Shorthand for `NodeData::create_node(NodeType::Br)`.
    ///
    /// # Returns
    ///
    /// A new `NodeData` instance initialized via `create_br` (for example `NodeData::create_br(...)`).
    #[inline]
    #[must_use]
    pub const fn create_br() -> Self {
        Self::create_node(NodeType::Br)
    }

    /// Creates a raw text leaf node for use inside a block-level container (`div`, `p`, `h1`, ...).
    /// Bare text nodes have no layout box and ignore styles, callbacks, `tab_index`, and `dataset`; prefer `Dom::create_*_with_text` constructors.
    ///
    /// # Arguments
    ///
    /// * `value` - Value string (for example `"Hello"`).
    ///
    /// # Returns
    ///
    /// A new `NodeData` instance initialized via `create_text_do_not_use_without_block_level_wrapper` (for example `NodeData::create_text_do_not_use_without_block_level_wrapper(...)`).
    #[inline]
    pub fn create_text_do_not_use_without_block_level_wrapper<S: Into<AzString>>(value: S) -> Self {
        Self::create_node(NodeType::Text(BoxOrStatic::heap(
            azul_css::input_chars::normalize_input_az_string(value.into()),
        )))
    }

    /// Shorthand for `NodeData::create_node(NodeType::Image(image_id))`.
    ///
    /// # Arguments
    ///
    /// * `image` - Encoded or decoded `ImageRef` asset handle (for example `ImageRef::decode_png(...)`).
    ///
    /// # Returns
    ///
    /// A new `NodeData` instance initialized via `create_image` (for example `NodeData::create_image(...)`).
    #[inline]
    #[must_use]
    pub fn create_image(image: ImageRef) -> Self {
        Self::create_node(NodeType::Image(BoxOrStatic::heap(image)))
    }

    /// Constructs a `VirtualView` node initialized with user state `data` and virtual render `callback`.
    ///
    /// # Arguments
    ///
    /// * `data` - Caller-owned user state passed through to the callback via `RefAny` (for example `RefAny::new(MyState::default())`).
    /// * `callback` - Callback of type `VirtualViewCallback` invoked by `NodeData::create_virtual_view` (`VirtualViewCallback` callback wrapper).
    ///
    /// # Returns
    ///
    /// A new `NodeData` instance initialized via `create_virtual_view` (for example `NodeData::create_virtual_view(...)`).
    #[inline]
    pub fn create_virtual_view(data: RefAny, callback: impl Into<VirtualViewCallback>) -> Self {
        let mut nd = Self::create_node(NodeType::VirtualView);
        let ext = nd
            .extra
            .get_or_insert_with(|| Box::new(NodeDataExt::default()));
        ext.virtual_view = Some(VirtualViewNode {
            callback: callback.into(),
            refany: data,
            version: None,
        });
        nd
    }

    /// A `<webview>` showing the page `src`, its cookies and storage in the
    /// app's ephemeral store (see `NodeType::WebView`). The page is the
    /// node's `src` attribute, as on an iframe.
    ///
    /// # Arguments
    ///
    /// * `src` - Src string (for example `"Hello"`).
    ///
    /// # Returns
    ///
    /// A new `NodeData` instance initialized via `create_webview` (for example `NodeData::create_webview(...)`).
    #[must_use]
    pub fn create_webview(src: AzString) -> Self {
        Self::create_webview_with_config(src, crate::webview::WebViewConfig::ephemeral())
    }

    /// `create_webview` with an explicit configuration (a persistent
    /// store: `WebViewConfig::persistent()`).
    ///
    /// # Arguments
    ///
    /// * `src` - Src string (for example `"Hello"`).
    /// * `config` - Config parameter (`WebViewConfig`, passed as `WebViewConfig`).
    ///
    /// # Returns
    ///
    /// A new `NodeData` instance initialized via `create_webview_with_config` (for example `NodeData::create_webview_with_config(...)`).
    #[must_use]
    pub fn create_webview_with_config(
        src: AzString,
        config: crate::webview::WebViewConfig,
    ) -> Self {
        let mut nd = Self::create_node(NodeType::WebView(config));
        nd.set_attributes(vec![AttributeType::Src(src)].into());
        nd
    }

    // -- Accessibility-aware NodeData constructors --
    // Each a11y-able element has two constructors: the canonical one takes a
    // `SmallAriaInfo` so the caller must opt in to an accessible name, and the
    // `*_no_a11y` variant is a deliberate escape hatch with a longer name.

    fn with_attribute(mut self, attr: AttributeType) -> Self {
        let mut v = self.attributes().clone().into_library_owned_vec();
        v.push(attr);
        self.set_attributes(v.into());
        self
    }

    /// Creates a button `NodeData` with accessibility information.
    ///
    /// # Arguments
    ///
    /// * `aria` - Aria parameter (`SmallAriaInfo`, passed as `SmallAriaInfo`).
    ///
    /// # Returns
    ///
    /// A new `NodeData` instance initialized via `create_button` (for example `NodeData::create_button(...)`).
    #[inline]
    #[allow(clippy::needless_pass_by_value)] // owned azul C-ABI value taken by value (FFI ownership-transfer convention)
    #[must_use]
    pub fn create_button(aria: SmallAriaInfo) -> Self {
        let mut nd = Self::create_node(NodeType::Button);
        nd.set_accessibility_info(aria.to_full_info());
        nd
    }

    /// Creates a button `NodeData` without accessibility information.
    ///
    /// # Returns
    ///
    /// A new `NodeData` instance initialized via `create_button_no_a11y` (for example `NodeData::create_button_no_a11y(...)`).
    #[inline]
    #[must_use]
    pub const fn create_button_no_a11y() -> Self {
        Self::create_node(NodeType::Button)
    }

    /// Creates an anchor `NodeData` with an href and accessibility information.
    ///
    /// # Arguments
    ///
    /// * `href` - Href string (for example `"https://example.com"`).
    /// * `aria` - Aria parameter (`SmallAriaInfo`, passed as `SmallAriaInfo`).
    ///
    /// # Returns
    ///
    /// A new `NodeData` instance initialized via `create_a` (for example `NodeData::create_a(...)`).
    #[inline]
    #[allow(clippy::needless_pass_by_value)] // owned azul C-ABI value taken by value (FFI ownership-transfer convention)
    #[must_use]
    pub fn create_a(href: AzString, aria: SmallAriaInfo) -> Self {
        let mut nd = Self::create_node(NodeType::A).with_attribute(AttributeType::Href(href));
        nd.set_accessibility_info(aria.to_full_info());
        nd
    }

    /// Creates an anchor `NodeData` with an href but no accessibility information.
    ///
    /// # Arguments
    ///
    /// * `href` - Href string (for example `"https://example.com"`).
    ///
    /// # Returns
    ///
    /// A new `NodeData` instance initialized via `create_a_no_a11y` (for example `NodeData::create_a_no_a11y(...)`).
    #[inline]
    #[must_use]
    pub fn create_a_no_a11y(href: AzString) -> Self {
        Self::create_node(NodeType::A).with_attribute(AttributeType::Href(href))
    }

    /// Creates an input `NodeData` with accessibility information.
    ///
    /// # Arguments
    ///
    /// * `input_type` - Input type string (for example `"Hello"`).
    /// * `name` - Identifier or symbolic name string (for example `"main"`).
    /// * `label` - Visible display label string (for example `"Submit"`).
    /// * `aria` - Aria parameter (`SmallAriaInfo`, passed as `SmallAriaInfo`).
    ///
    /// # Returns
    ///
    /// A new `NodeData` instance initialized via `create_input` (for example `NodeData::create_input(...)`).
    #[inline]
    #[allow(clippy::needless_pass_by_value)] // owned azul C-ABI value taken by value (FFI ownership-transfer convention)
    #[must_use]
    pub fn create_input(
        input_type: AzString,
        name: AzString,
        label: AzString,
        aria: SmallAriaInfo,
    ) -> Self {
        let mut nd = Self::create_node(NodeType::Input)
            .with_attribute(AttributeType::InputType(input_type))
            .with_attribute(AttributeType::Name(name))
            .with_attribute(AttributeType::AriaLabel(label));
        nd.set_accessibility_info(aria.to_full_info());
        nd
    }

    /// Creates an input `NodeData` without accessibility information.
    ///
    /// # Arguments
    ///
    /// * `input_type` - Input type string (for example `"Hello"`).
    /// * `name` - Identifier or symbolic name string (for example `"main"`).
    /// * `label` - Visible display label string (for example `"Submit"`).
    ///
    /// # Returns
    ///
    /// A new `NodeData` instance initialized via `create_input_no_a11y` (for example `NodeData::create_input_no_a11y(...)`).
    #[inline]
    #[must_use]
    pub fn create_input_no_a11y(input_type: AzString, name: AzString, label: AzString) -> Self {
        Self::create_node(NodeType::Input)
            .with_attribute(AttributeType::InputType(input_type))
            .with_attribute(AttributeType::Name(name))
            .with_attribute(AttributeType::AriaLabel(label))
    }

    /// Creates a textarea `NodeData` with accessibility information.
    ///
    /// # Arguments
    ///
    /// * `name` - Identifier or symbolic name string (for example `"main"`).
    /// * `label` - Visible display label string (for example `"Submit"`).
    /// * `aria` - Aria parameter (`SmallAriaInfo`, passed as `SmallAriaInfo`).
    ///
    /// # Returns
    ///
    /// A new `NodeData` instance initialized via `create_textarea` (for example `NodeData::create_textarea(...)`).
    #[inline]
    #[allow(clippy::needless_pass_by_value)] // owned azul C-ABI value taken by value (FFI ownership-transfer convention)
    #[must_use]
    pub fn create_textarea(name: AzString, label: AzString, aria: SmallAriaInfo) -> Self {
        let mut nd = Self::create_node(NodeType::TextArea)
            .with_attribute(AttributeType::Name(name))
            .with_attribute(AttributeType::AriaLabel(label));
        nd.set_accessibility_info(aria.to_full_info());
        nd
    }

    /// Creates a textarea `NodeData` without accessibility information.
    ///
    /// # Arguments
    ///
    /// * `name` - Identifier or symbolic name string (for example `"main"`).
    /// * `label` - Visible display label string (for example `"Submit"`).
    ///
    /// # Returns
    ///
    /// A new `NodeData` instance initialized via `create_textarea_no_a11y` (for example `NodeData::create_textarea_no_a11y(...)`).
    #[inline]
    #[must_use]
    pub fn create_textarea_no_a11y(name: AzString, label: AzString) -> Self {
        Self::create_node(NodeType::TextArea)
            .with_attribute(AttributeType::Name(name))
            .with_attribute(AttributeType::AriaLabel(label))
    }

    /// Creates a select `NodeData` with accessibility information.
    ///
    /// # Arguments
    ///
    /// * `name` - Identifier or symbolic name string (for example `"main"`).
    /// * `label` - Visible display label string (for example `"Submit"`).
    /// * `aria` - Aria parameter (`SmallAriaInfo`, passed as `SmallAriaInfo`).
    ///
    /// # Returns
    ///
    /// A new `NodeData` instance initialized via `create_select` (for example `NodeData::create_select(...)`).
    #[inline]
    #[allow(clippy::needless_pass_by_value)] // owned azul C-ABI value taken by value (FFI ownership-transfer convention)
    #[must_use]
    pub fn create_select(name: AzString, label: AzString, aria: SmallAriaInfo) -> Self {
        let mut nd = Self::create_node(NodeType::Select)
            .with_attribute(AttributeType::Name(name))
            .with_attribute(AttributeType::AriaLabel(label));
        nd.set_accessibility_info(aria.to_full_info());
        nd
    }

    /// Creates a select `NodeData` without accessibility information.
    ///
    /// # Arguments
    ///
    /// * `name` - Identifier or symbolic name string (for example `"main"`).
    /// * `label` - Visible display label string (for example `"Submit"`).
    ///
    /// # Returns
    ///
    /// A new `NodeData` instance initialized via `create_select_no_a11y` (for example `NodeData::create_select_no_a11y(...)`).
    #[inline]
    #[must_use]
    pub fn create_select_no_a11y(name: AzString, label: AzString) -> Self {
        Self::create_node(NodeType::Select)
            .with_attribute(AttributeType::Name(name))
            .with_attribute(AttributeType::AriaLabel(label))
    }

    /// Creates a table `NodeData` with accessibility information.
    ///
    /// # Arguments
    ///
    /// * `aria` - Aria parameter (`SmallAriaInfo`, passed as `SmallAriaInfo`).
    ///
    /// # Returns
    ///
    /// A new `NodeData` instance initialized via `create_table` (for example `NodeData::create_table(...)`).
    #[inline]
    #[allow(clippy::needless_pass_by_value)] // owned azul C-ABI value taken by value (FFI ownership-transfer convention)
    #[must_use]
    pub fn create_table(aria: SmallAriaInfo) -> Self {
        let mut nd = Self::create_node(NodeType::Table);
        nd.set_accessibility_info(aria.to_full_info());
        nd
    }

    /// Creates a table `NodeData` without accessibility information.
    ///
    /// # Returns
    ///
    /// A new `NodeData` instance initialized via `create_table_no_a11y` (for example `NodeData::create_table_no_a11y(...)`).
    #[inline]
    #[must_use]
    pub const fn create_table_no_a11y() -> Self {
        Self::create_node(NodeType::Table)
    }

    /// Creates a label `NodeData` with an associated control ID and accessibility information.
    ///
    /// # Arguments
    ///
    /// * `for_id` - For id string (for example `"Hello"`).
    /// * `aria` - Aria parameter (`SmallAriaInfo`, passed as `SmallAriaInfo`).
    ///
    /// # Returns
    ///
    /// A new `NodeData` instance initialized via `create_label` (for example `NodeData::create_label(...)`).
    #[inline]
    #[allow(clippy::needless_pass_by_value)] // owned azul C-ABI value taken by value (FFI ownership-transfer convention)
    #[must_use]
    pub fn create_label(for_id: AzString, aria: SmallAriaInfo) -> Self {
        let mut nd = Self::create_node(NodeType::Label).with_attribute(AttributeType::Custom(
            AttributeNameValue {
                attr_name: "for".into(),
                value: for_id,
            },
        ));
        nd.set_accessibility_info(aria.to_full_info());
        nd
    }

    /// Creates a label `NodeData` with an associated control ID but no accessibility information.
    ///
    /// # Arguments
    ///
    /// * `for_id` - For id string (for example `"Hello"`).
    ///
    /// # Returns
    ///
    /// A new `NodeData` instance initialized via `create_label_no_a11y` (for example `NodeData::create_label_no_a11y(...)`).
    #[inline]
    #[must_use]
    pub fn create_label_no_a11y(for_id: AzString) -> Self {
        Self::create_node(NodeType::Label).with_attribute(AttributeType::Custom(
            AttributeNameValue {
                attr_name: "for".into(),
                value: for_id,
            },
        ))
    }

    /// Checks whether this node is of the given node type (div, image, text).
    #[inline]
    #[allow(clippy::needless_pass_by_value)] // owned azul C-ABI value taken by value (FFI ownership-transfer convention)
    #[must_use]
    pub fn is_node_type(&self, searched_type: NodeType) -> bool {
        self.node_type == searched_type
    }

    /// Checks whether this node has the searched ID attached.
    ///
    /// # Arguments
    ///
    /// * `id` - Id string (for example `"main-panel"`).
    ///
    /// # Returns
    ///
    /// `true` if the condition holds, or `false` otherwise.
    #[must_use]
    pub fn has_id(&self, id: &str) -> bool {
        self.attributes()
            .iter()
            .any(|attr| attr.as_id() == Some(id))
    }

    /// Checks whether this node has the searched class attached.
    ///
    /// # Arguments
    ///
    /// * `class` - Class string (for example `"primary-btn"`).
    ///
    /// # Returns
    ///
    /// `true` if the condition holds, or `false` otherwise.
    #[must_use]
    pub fn has_class(&self, class: &str) -> bool {
        self.attributes()
            .iter()
            .any(|attr| attr.as_class() == Some(class))
    }

    /// Returns `true` if a context menu is attached to this node.
    ///
    /// # Returns
    ///
    /// `true` if the condition holds, or `false` otherwise.
    #[must_use]
    pub fn has_context_menu(&self) -> bool {
        self.extra
            .as_ref()
            .is_some_and(|m| m.context_menu.is_some())
    }

    /// Returns `true` if this node is a `NodeType::Text` leaf text node.
    ///
    /// # Returns
    ///
    /// `true` if the condition holds, or `false` otherwise.
    #[must_use]
    pub const fn is_text_node(&self) -> bool {
        matches!(self.node_type, NodeType::Text(_))
    }

    /// Returns `true` if this node is a `NodeType::VirtualView` placeholder.
    ///
    /// # Returns
    ///
    /// `true` if the condition holds, or `false` otherwise.
    #[must_use]
    pub const fn is_virtual_view_node(&self) -> bool {
        matches!(self.node_type, NodeType::VirtualView)
    }

    /// Whether this node is a replaced element the layout sizes from its own
    /// box - an image, a `VirtualView` or a `<webview>`: no flow content, an
    /// intrinsic size (its natural one, or 300x150), and a `width` / `height`
    /// that apply even when it is inline. The one predicate the solver's
    /// sizing paths share, so another kind of embedded view is one arm here.
    #[must_use]
    pub const fn is_sized_replaced_node(&self) -> bool {
        matches!(
            self.node_type,
            NodeType::Image(_) | NodeType::VirtualView | NodeType::WebView(_)
        )
    }

    // NOTE: Getters are used here in order to allow changing the memory allocator for the NodeData
    // in the future (which is why the fields are all private).

    #[inline]
    #[must_use]
    pub const fn get_node_type(&self) -> &NodeType {
        &self.node_type
    }
    #[inline]
    pub fn get_dataset_mut(&mut self) -> Option<&mut RefAny> {
        self.extra.as_mut().and_then(|e| e.dataset.as_mut())
    }
    #[inline]
    #[must_use]
    pub fn get_dataset(&self) -> Option<&RefAny> {
        self.extra.as_ref().and_then(|e| e.dataset.as_ref())
    }
    /// Take the dataset out of the node, replacing it with None.
    pub fn take_dataset(&mut self) -> Option<RefAny> {
        self.extra.as_mut().and_then(|e| e.dataset.take())
    }
    /// Returns IDs and classes as a computed `IdOrClassVec`.
    /// Note: this allocates a new vec each time, prefer `has_id()`/`has_class()` for checks.
    ///
    /// # Returns
    ///
    /// The requested ids and classes as `IdOrClassVec` (passed as `IdOrClassVec`).
    #[inline]
    #[must_use]
    pub fn get_ids_and_classes(&self) -> IdOrClassVec {
        let v: Vec<IdOrClass> = self
            .attributes()
            .as_ref()
            .iter()
            .filter_map(|attr| match attr {
                AttributeType::Id(s) => Some(IdOrClass::Id(s.clone())),
                AttributeType::Class(s) => Some(IdOrClass::Class(s.clone())),
                _ => None,
            })
            .collect();
        v.into()
    }
    #[inline]
    #[must_use]
    pub const fn get_callbacks(&self) -> &CoreCallbackDataVec {
        &self.callbacks
    }
    #[inline]
    #[must_use]
    pub const fn get_style(&self) -> &azul_css::css::Css {
        &self.style
    }

    #[inline]
    #[must_use]
    pub fn get_svg_data(&self) -> Option<&SvgNodeData> {
        self.extra.as_ref().and_then(|e| e.svg_data.as_ref())
    }

    /// Is this node an image whose content is a null/placeholder image?
    ///
    /// Capture widgets (camera, screencapture, microphone level) build their
    /// node with `ImageRef::null_image(...)` and fill it by writeback later, so
    /// "placeholder" means "no frame yet" — see `diff::transfer_states`, which
    /// uses this to keep the previous frame visible across a DOM rebuild
    /// instead of flashing back to the placeholder.
    #[must_use]
    pub fn image_is_placeholder(&self) -> bool {
        match &self.node_type {
            NodeType::Image(img) => img.as_ref().is_null_image(),
            _ => false,
        }
    }

    /// Clone this node's `ImageRef`, if it is an image node.
    #[must_use]
    pub fn get_image_ref_cloned(&self) -> Option<ImageRef> {
        match &self.node_type {
            NodeType::Image(img) => Some(img.as_ref().clone()),
            _ => None,
        }
    }

    /// Replace this node's image. No-op on non-image nodes.
    pub fn set_image_ref(&mut self, image: ImageRef) {
        if let NodeType::Image(slot) = &mut self.node_type {
            *slot = BoxOrStatic::heap(image);
        }
    }

    /// Legacy accessor for raster clip mask. Returns `Some` only for `SvgNodeData::ImageClipMask`.
    #[inline]
    #[must_use]
    pub fn get_image_clip_mask(&self) -> Option<&ImageMask> {
        match self.get_svg_data()? {
            SvgNodeData::ImageClipMask(m) => Some(m),
            _ => None,
        }
    }
    /// Returns the explicit `TabIndex` assigned to this node, or `None`.
    ///
    /// # Returns
    ///
    /// `OptionTabIndex::Some(TabIndex)` when available, or `OptionTabIndex::None` if absent.
    #[inline]
    #[must_use]
    pub const fn get_tab_index(&self) -> Option<TabIndex> {
        self.flags.get_tab_index()
    }
    #[inline]
    #[must_use]
    pub fn get_accessibility_info(&self) -> Option<&AccessibilityInfo> {
        self.accessibility.as_deref()
    }
    #[inline]
    #[must_use]
    pub fn get_menu_bar(&self) -> Option<&Menu> {
        self.extra.as_ref().and_then(|e| e.menu_bar.as_deref())
    }
    #[inline]
    #[must_use]
    pub fn get_context_menu(&self) -> Option<&Menu> {
        self.extra.as_ref().and_then(|e| e.context_menu.as_deref())
    }

    /// Returns whether this node is an anonymous box generated for table layout.
    ///
    /// # Returns
    ///
    /// `true` if the condition holds, or `false` otherwise.
    #[inline]
    #[must_use]
    pub const fn is_anonymous(&self) -> bool {
        self.flags.is_anonymous()
    }

    /// Sets what the node is.
    ///
    /// A text holds its characters as the input rule has them (`azul_css::input_chars`), as
    /// every text a node is given does.
    #[inline]
    pub fn set_node_type(&mut self, node_type: NodeType) {
        self.node_type = node_type_with_ruled_text(node_type);
    }
    #[inline]
    /// The node's component-attached animation functions (empty for the
    /// ~100% of nodes that have none — no `extra` allocation is made by
    /// reading).
    #[must_use]
    pub fn animation_callbacks(&self) -> &[crate::resources::AnimationFunction] {
        self.extra
            .as_ref()
            .map_or(&[], |e| e.animation_callbacks.as_slice())
    }

    /// Attach a presence-animation function under `name`, resolvable from
    /// this node's `-azul-animation-in` / `-azul-animation-out` after
    /// stylesheet `@keyframes`. `callback` is the TYPE-ERASED
    /// `azul_layout::callbacks::ZombieAnimFnType` fn pointer cast to
    /// `usize` (the type-erased `ZombieAnimCallback.cb`).
    ///
    /// # Arguments
    ///
    /// * `name` - Identifier or symbolic name string (for example `"main"`).
    /// * `callback` - Callback of type `ZombieAnimCallback` invoked by `NodeData::add_animation_callback` (`ZombieAnimCallback` callback wrapper).
    /// * `data` - Caller-owned user state passed through to the callback via `RefAny` (for example `RefAny::new(MyState::default())`).
    pub fn add_animation_callback(
        &mut self,
        name: AzString,
        callback: crate::resources::ZombieAnimCallback,
        data: RefAny,
    ) {
        self.extra
            .get_or_insert_with(|| Box::new(NodeDataExt::default()))
            .animation_callbacks
            .push(crate::resources::AnimationFunction {
                name,
                callback,
                data,
            });
    }

    /// Stamp an app-chosen marker string on this node - see
    /// `NodeDataExt::marker`. `None` clears it.
    ///
    /// # Arguments
    ///
    /// * `marker` - Optional `OptionString` specifying marker (pass `None` to use the default or omit).
    pub fn set_marker(&mut self, marker: OptionString) {
        match marker {
            OptionString::None => {
                if let Some(ext) = self.extra.as_mut() {
                    ext.marker = None;
                }
            }
            OptionString::Some(s) => {
                self.extra
                    .get_or_insert_with(|| Box::new(NodeDataExt::default()))
                    .marker = Some(s);
            }
        }
    }

    /// The marker string stamped on this node, if any.
    #[must_use]
    pub fn get_marker(&self) -> Option<&AzString> {
        self.extra.as_ref().and_then(|ext| ext.marker.as_ref())
    }

    /// Whether this node is generated content: a `::before` or `::after`
    /// the styling made for its parent from a `content` rule, or the
    /// `::marker` of an inline list item - not a node the DOM was built with
    /// (see `crate::generated_content`).
    #[must_use]
    pub const fn is_generated_content(&self) -> bool {
        matches!(
            self.node_type,
            NodeType::Before
                | NodeType::After
                | NodeType::Marker
                | NodeType::FootnoteCall
                | NodeType::FootnoteMarker
        )
    }

    /// Whether this node is drawn as part of its parent and takes its
    /// interaction states (see `NodeDataExt::part_of_parent`).
    #[must_use]
    pub fn is_part_of_parent(&self) -> bool {
        self.extra.as_ref().is_some_and(|ext| ext.part_of_parent)
    }

    /// Marks this node as drawn as part of its parent: it is hovered,
    /// pressed and focused whenever its parent is, as a browser's
    /// `::before` / `::after` are.
    pub fn set_part_of_parent(&mut self, part: bool) {
        if part {
            self.extra
                .get_or_insert_with(|| Box::new(NodeDataExt::default()))
                .part_of_parent = true;
        } else if let Some(ext) = self.extra.as_mut() {
            ext.part_of_parent = false;
        }
    }

    /// The Fluent key this node's text was translated from, if it was (see
    /// `NodeDataExt::l10n_key`).
    #[must_use]
    pub fn get_localization_key(&self) -> Option<&AzString> {
        self.extra.as_ref().and_then(|ext| ext.l10n_key.as_ref())
    }

    /// Record (or forget) the Fluent key this node's text was translated from.
    pub fn set_localization_key(&mut self, key: Option<AzString>) {
        match key {
            None => {
                if let Some(ext) = self.extra.as_mut() {
                    ext.l10n_key = None;
                }
            }
            Some(key) => {
                self.extra
                    .get_or_insert_with(|| Box::new(NodeDataExt::default()))
                    .l10n_key = Some(key);
            }
        }
    }

    /// Attaches an app-defined marker string resolvable to `(DomId, NodeId)` via `CallbackInfo::get_node_id_by_marker` without affecting CSS matching (`None` clears it).
    ///
    /// # Arguments
    ///
    /// * `marker` - Optional `OptionString` specifying marker (pass `None` to use the default or omit).
    ///
    /// # Returns
    ///
    /// Updated `NodeData` with `marker` configured, allowing chained builder calls.
    #[inline]
    #[must_use]
    pub fn with_marker(mut self, marker: OptionString) -> Self {
        self.set_marker(marker);
        self
    }

    /// Attach the arguments (`$name` → value) a localizable text is
    /// formatted with. They apply to this node's own text when it is an
    /// `AzString::tr` key, and otherwise to its direct text children - the
    /// shape `Dom::create_p_with_text(AzString::tr(key))` builds.
    pub fn set_fluent_args<I: Into<FluentArgKVVec>>(&mut self, args: I) {
        self.fluent_args = Some(Box::new(args.into()));
    }

    /// Builder form of [`Self::set_fluent_args`].
    #[inline]
    #[must_use]
    pub fn with_fluent_args<I: Into<FluentArgKVVec>>(mut self, args: I) -> Self {
        self.set_fluent_args(args);
        self
    }

    /// Replaces the optional `RefAny` dataset stored on this node.
    ///
    /// # Arguments
    ///
    /// * `data` - Optional `OptionRefAny` specifying data (pass `None` to use the default or omit).
    pub fn set_dataset(&mut self, data: OptionRefAny) {
        match data {
            OptionRefAny::None => {
                if let Some(ext) = self.extra.as_mut() {
                    ext.dataset = None;
                }
            }
            OptionRefAny::Some(r) => {
                self.extra
                    .get_or_insert_with(|| Box::new(NodeDataExt::default()))
                    .dataset = Some(r);
            }
        }
    }
    /// Sets the IDs and classes by converting `IdOrClassVec` entries into
    /// `AttributeType::Id`/`AttributeType::Class` and merging them into `self.attributes`.
    /// Any existing Id/Class attributes are removed first.
    ///
    /// # Arguments
    ///
    /// * `ids_and_classes` - Ids and classes parameter (`IdOrClassVec`, passed as `IdOrClassVec`).
    #[inline]
    #[allow(clippy::needless_pass_by_value)] // owned azul C-ABI value taken by value (FFI
                                             // ownership-transfer convention)
    pub fn set_ids_and_classes(&mut self, ids_and_classes: IdOrClassVec) {
        // Remove existing Id/Class from attributes
        let mut v: AttributeTypeVec = Vec::new().into();
        mem::swap(&mut v, self.attributes_mut());
        let mut v = v.into_library_owned_vec();
        v.retain(|a| !matches!(a, AttributeType::Id(_) | AttributeType::Class(_)));
        // Convert and append
        for ioc in ids_and_classes.as_ref() {
            match ioc {
                IdOrClass::Id(s) => v.push(AttributeType::Id(s.clone())),
                IdOrClass::Class(s) => v.push(AttributeType::Class(s.clone())),
            }
        }
        self.set_attributes(v.into());
    }
    /// Replaces this node's entire callback vector.
    ///
    /// # Arguments
    ///
    /// * `callbacks` - Callbacks parameter (`CoreCallbackDataVec`, `CoreCallbackDataVec` callback wrapper).
    #[inline]
    pub fn set_callbacks(&mut self, callbacks: CoreCallbackDataVec) {
        self.callbacks = callbacks;
    }
    /// Legacy: replace this node's inline style with a flat list of property+conditions.
    /// Each entry becomes a single-declaration rule at `rule_priority::INLINE`. Prefer
    /// `set_style` (or `with_style` / `with_css(&str)`) for new code.
    #[inline]
    pub fn set_css_props(&mut self, css_props: CssPropertyWithConditionsVec) {
        self.style = css_props.into();
    }
    /// Upsert one runtime-patched CSS property into this node's inline style.
    ///
    /// Every UNCONDITIONAL inline declaration of the same property type is
    /// removed (a patch replaces the property's resting value), then the new
    /// value is appended as its own unconditional rule at
    /// `rule_priority::INLINE`. Conditional declarations (`:hover` styles,
    /// `@media` rules) are left untouched: a runtime patch changes the
    /// property's base value, not the node's whole style.
    ///
    /// The content chokepoint used to `set_css_props(vec![patch])` here,
    /// which REPLACED the entire inline style — a gallery panel patched to
    /// `display: flex` lost its `position: absolute; top: ...` and flowed
    /// into the row, off-window. Remove-then-append also keeps repeated
    /// toggles from growing the style without bound.
    pub fn upsert_inline_css_property(&mut self, prop: azul_css::props::property::CssProperty) {
        use azul_css::css::{rule_priority, CssDeclaration, CssPath, CssRuleBlock};

        let ty = prop.get_type();
        let mut rules = mem::take(&mut self.style.rules).into_library_owned_vec();
        for rule in &mut rules {
            if !rule.conditions.as_ref().is_empty() {
                continue;
            }
            let mut decls = mem::take(&mut rule.declarations).into_library_owned_vec();
            decls.retain(|d| match d {
                CssDeclaration::Static(p) => p.get_type() != ty,
                CssDeclaration::Dynamic(_) | CssDeclaration::CustomProperty(_) => true,
            });
            rule.declarations = decls.into();
        }
        // Drop rules the retain above emptied out entirely.
        rules.retain(|r| !r.declarations.as_ref().is_empty());
        rules.push(CssRuleBlock {
            path: CssPath {
                selectors: Vec::new().into(),
            },
            declarations: alloc::vec![CssDeclaration::Static(prop)].into(),
            conditions: Vec::new().into(),
            priority: rule_priority::INLINE,
        });
        self.style.rules = rules.into();
    }
    /// Replace this node's inline style with a `Css` value. The Css's rules apply only
    /// to this node (implicit `:scope`).
    #[inline]
    pub fn set_style(&mut self, style: azul_css::css::Css) {
        self.style = style;
    }
    /// Attaches an alpha `ImageMask` clip mask to this node.
    ///
    /// # Arguments
    ///
    /// * `clip_mask` - Clip mask parameter (`ImageMask`, passed as `ImageMask`).
    #[inline]
    pub fn set_clip_mask(&mut self, clip_mask: ImageMask) {
        self.extra
            .get_or_insert_with(|| Box::new(NodeDataExt::default()))
            .svg_data = Some(SvgNodeData::ImageClipMask(clip_mask));
    }
    #[inline]
    pub fn set_svg_data(&mut self, data: SvgNodeData) {
        self.extra
            .get_or_insert_with(|| Box::new(NodeDataExt::default()))
            .svg_data = Some(data);
    }
    /// Sets the keyboard `TabIndex` focus flag on this node.
    ///
    /// # Arguments
    ///
    /// * `tab_index` - Tab index parameter (`TabIndex`, passed as `TabIndex`).
    #[inline]
    pub const fn set_tab_index(&mut self, tab_index: TabIndex) {
        self.flags.set_tab_index(Some(tab_index));
    }
    /// Sets the contenteditable flag for this node, enabling inline text editing.
    ///
    /// # Arguments
    ///
    /// * `contenteditable` - Boolean flag controlling `contenteditable` (`true` or `false`).
    #[inline]
    pub const fn set_contenteditable(&mut self, contenteditable: bool) {
        self.flags.set_contenteditable_mut(contenteditable);
    }
    /// Returns whether this node is marked as contenteditable.
    ///
    /// # Returns
    ///
    /// `true` if the condition holds, or `false` otherwise.
    #[inline]
    #[must_use]
    pub const fn is_contenteditable(&self) -> bool {
        self.flags.is_contenteditable()
    }
    /// Sets what assistive technology is told about the node.
    ///
    /// The texts it speaks hold their characters as the input rule has them
    /// (`azul_css::input_chars`), as every text a node is given does.
    ///
    /// # Arguments
    ///
    /// * `accessibility_info` - Accessibility info parameter (`AccessibilityInfo`, passed as `AccessibilityInfo`).
    #[inline]
    pub fn set_accessibility_info(&mut self, accessibility_info: AccessibilityInfo) {
        self.accessibility = Some(Box::new(accessibility_info_with_ruled_text(
            accessibility_info,
        )));
    }

    /// Marks this node as an anonymous box (generated for table layout).
    ///
    /// # Arguments
    ///
    /// * `is_anonymous` - Whether to anonymous (`true` or `false`).
    #[inline]
    pub const fn set_anonymous(&mut self, is_anonymous: bool) {
        self.flags.set_anonymous(is_anonymous);
    }
    /// Attaches a retained `Menu` as this node's menu bar.
    ///
    /// # Arguments
    ///
    /// * `menu_bar` - Menu bar parameter (`Menu`, passed as `Menu`).
    #[inline]
    pub fn set_menu_bar(&mut self, menu_bar: Menu) {
        self.extra
            .get_or_insert_with(|| Box::new(NodeDataExt::default()))
            .menu_bar = Some(Box::new(menu_bar));
    }
    /// Attaches a retained `Menu` as this node's context menu.
    ///
    /// # Arguments
    ///
    /// * `context_menu` - Context menu parameter (`Menu`, passed as `Menu`).
    #[inline]
    pub fn set_context_menu(&mut self, context_menu: Menu) {
        self.extra
            .get_or_insert_with(|| Box::new(NodeDataExt::default()))
            .context_menu = Some(Box::new(context_menu));
    }

    /// Sets a stable key for this node used in reconciliation.
    ///
    /// This key is used to track node identity across DOM updates, enabling
    /// the framework to distinguish between "moving" a node and "destroying/creating" one.
    /// This is crucial for correct lifecycle events when lists are reordered.
    ///
    /// # Example
    /// ```rust
    /// # use azul_core::dom::NodeData;
    /// # let mut node_data = NodeData::create_div();
    /// node_data.set_key("user-123");
    /// ```
    #[inline]
    pub fn set_key<K: Hash>(&mut self, key: K) {
        use core::hash::Hasher;
        let mut hasher = crate::hash::DefaultHasher::new();
        key.hash(&mut hasher);
        self.extra
            .get_or_insert_with(|| Box::new(NodeDataExt::default()))
            .key = Some(hasher.finish());
    }

    /// Gets the key for this node, if set.
    #[inline]
    #[must_use]
    pub fn get_key(&self) -> Option<u64> {
        self.extra.as_ref().and_then(|ext| ext.key)
    }

    /// Takes over what made `original` THIS node in the app's tree - its
    /// ids and classes, callbacks, tab stop, dataset, key, context menu and
    /// accessibility info - for a node that REPLACES it (a resolved icon).
    /// `self`'s own ids, classes and callbacks stay, after the original's;
    /// the single-valued ones are taken where `self` has none.
    ///
    /// A resolver builds its replacement from the original's style alone, so
    /// `Dom::create_icon("play").with_id(..).with_callback(Click, ..)` - an
    /// icon button - lost its click, the id the E2E finds it by, the class
    /// its CSS selects and its tab stop.
    pub(crate) fn carry_identity_from(&mut self, original: &Self) {
        let mut ids_and_classes = original.get_ids_and_classes().into_library_owned_vec();
        for own in self.get_ids_and_classes().as_ref() {
            if !ids_and_classes.contains(own) {
                ids_and_classes.push(own.clone());
            }
        }
        self.set_ids_and_classes(ids_and_classes.into());

        if !original.callbacks.as_ref().is_empty() {
            let mut callbacks = original.callbacks.clone().into_library_owned_vec();
            callbacks.extend(self.callbacks.as_ref().iter().cloned());
            self.callbacks = callbacks.into();
        }
        if self.get_tab_index().is_none() {
            if let Some(tab_index) = original.get_tab_index() {
                self.set_tab_index(tab_index);
            }
        }
        if self.get_dataset().is_none() {
            if let Some(dataset) = original.get_dataset() {
                self.set_dataset(OptionRefAny::Some(dataset.clone()));
            }
        }
        if self.get_key().is_none() {
            if let Some(key) = original.get_key() {
                self.extra
                    .get_or_insert_with(|| Box::new(NodeDataExt::default()))
                    .key = Some(key);
            }
        }
        if self.get_context_menu().is_none() {
            if let Some(menu) = original.get_context_menu() {
                self.set_context_menu(menu.clone());
            }
        }
        if self.get_accessibility_info().is_none() {
            if let Some(info) = original.get_accessibility_info() {
                self.set_accessibility_info(info.clone());
            }
        }
    }

    /// Sets a callback invoked during reconciliation to transfer state from a previous frame's dataset to the new node's dataset when their runtime types match.
    ///
    /// # Arguments
    ///
    /// * `callback` - Callback of type `DatasetMergeCallback` invoked by `NodeData::set_merge_callback` (`DatasetMergeCallback` callback wrapper).
    #[inline]
    pub fn set_merge_callback<C: Into<DatasetMergeCallback>>(&mut self, callback: C) {
        self.extra
            .get_or_insert_with(|| Box::new(NodeDataExt::default()))
            .dataset_merge_callback = Some(callback.into());
    }

    /// Gets the merge callback for this node, if set.
    ///
    /// # Returns
    ///
    /// `OptionDatasetMergeCallback::Some(DatasetMergeCallback)` when available, or `OptionDatasetMergeCallback::None` if absent.
    #[inline]
    #[must_use]
    pub fn get_merge_callback(&self) -> Option<DatasetMergeCallback> {
        self.extra
            .as_ref()
            .and_then(|ext| ext.dataset_merge_callback.clone())
    }

    /// Registers a lazy content builder for `<transient-window>`, invoked only when the popup or window becomes visible.
    ///
    /// # Arguments
    ///
    /// * `data` - Caller-owned user state passed through to the callback via `RefAny` (for example `RefAny::new(MyState::default())`).
    /// * `callback` - Callback of type `TransientContentCallback` invoked by `NodeData::set_transient_content` (`TransientContentCallback` callback wrapper).
    #[inline]
    pub fn set_transient_content<C: Into<TransientContentCallback>>(
        &mut self,
        data: RefAny,
        callback: C,
    ) {
        self.extra
            .get_or_insert_with(|| Box::new(NodeDataExt::default()))
            .transient_content = Some(TransientContentNode {
            callback: callback.into(),
            refany: data,
        });
    }

    /// What builds this node's transient content, if anything
    /// ([`Self::set_transient_content`]).
    #[inline]
    #[must_use]
    pub fn get_transient_content(&self) -> Option<&TransientContentNode> {
        self.extra.as_ref()?.transient_content.as_ref()
    }

    /// Takes off what builds this node's transient content.
    #[inline]
    pub fn take_transient_content(&mut self) -> Option<TransientContentNode> {
        self.extra.as_mut()?.transient_content.take()
    }

    /// Sets the component origin for this node.
    ///
    /// This stamps the node with information about which component rendered it,
    /// enabling the debugger to reconstruct the component invocation tree.
    #[inline]
    pub fn set_component_origin(&mut self, origin: ComponentOrigin) {
        self.extra
            .get_or_insert_with(|| Box::new(NodeDataExt::default()))
            .component_origin = Some(origin);
    }

    /// Gets the component origin for this node, if set.
    #[inline]
    #[must_use]
    pub fn get_component_origin(&self) -> Option<&ComponentOrigin> {
        self.extra
            .as_ref()
            .and_then(|ext| ext.component_origin.as_ref())
    }

    #[inline]
    #[must_use]
    pub fn with_menu_bar(mut self, menu_bar: Menu) -> Self {
        self.set_menu_bar(menu_bar);
        self
    }

    #[inline]
    #[must_use]
    pub fn with_context_menu(mut self, context_menu: Menu) -> Self {
        self.set_context_menu(context_menu);
        self
    }

    /// Appends an event callback entry (`event`, `data`, `callback`) to this node.
    ///
    /// # Arguments
    ///
    /// * `event` - Event filter determining when the callback triggers (for example `EventFilter::Hover(HoverEventFilter::MouseUp)`).
    /// * `data` - Caller-owned user state passed through to the callback via `RefAny` (for example `RefAny::new(MyState::default())`).
    /// * `callback` - Callback of type `CallbackType` invoked by `NodeData::add_callback` (`CallbackType` callback wrapper).
    #[inline]
    pub fn add_callback<C: Into<CoreCallback>>(
        &mut self,
        event: EventFilter,
        data: RefAny,
        callback: C,
    ) {
        let mut v: CoreCallbackDataVec = Vec::new().into();
        mem::swap(&mut v, &mut self.callbacks);
        let mut v = v.into_library_owned_vec();
        v.push(CoreCallbackData::create(event, data, callback));
        self.callbacks = v.into();
    }

    /// Appends an HTML `id` attribute to this node.
    ///
    /// # Arguments
    ///
    /// * `s` - S string (for example `"Hello"`).
    #[inline]
    pub fn add_id(&mut self, s: AzString) {
        let mut v: AttributeTypeVec = Vec::new().into();
        mem::swap(&mut v, self.attributes_mut());
        let mut v = v.into_library_owned_vec();
        v.push(AttributeType::Id(s));
        self.set_attributes(v.into());
    }
    /// Appends a CSS `class` attribute to this node.
    ///
    /// # Arguments
    ///
    /// * `s` - S string (for example `"Hello"`).
    #[inline]
    pub fn add_class(&mut self, s: AzString) {
        let mut v: AttributeTypeVec = Vec::new().into();
        mem::swap(&mut v, self.attributes_mut());
        let mut v = v.into_library_owned_vec();
        v.push(AttributeType::Class(s));
        self.set_attributes(v.into());
    }

    /// Add a CSS property with optional conditions (hover, focus, active, etc.).
    ///
    /// Wraps the property in a single-declaration rule at `rule_priority::INLINE`
    /// and appends it to this node's inline style.
    ///
    /// # Arguments
    ///
    /// * `p` - P parameter (`CssPropertyWithConditions`, passed as `CssPropertyWithConditions`).
    #[inline]
    pub fn add_css_property(&mut self, p: CssPropertyWithConditions) {
        use azul_css::css::{rule_priority, CssDeclaration, CssPath, CssRuleBlock};
        let rule = CssRuleBlock {
            path: CssPath {
                selectors: Vec::new().into(),
            },
            declarations: vec![CssDeclaration::Static(p.property)].into(),
            conditions: p.apply_if,
            priority: rule_priority::INLINE,
        };
        let mut v: azul_css::css::CssRuleBlockVec = Vec::new().into();
        mem::swap(&mut v, &mut self.style.rules);
        let mut v = v.into_library_owned_vec();
        v.push(rule);
        self.style.rules = v.into();
    }

    /// Calculates a deterministic node hash for this node.
    #[must_use]
    pub fn calculate_node_data_hash(&self) -> DomNodeHash {
        use core::hash::Hasher;
        let mut hasher = crate::hash::DefaultHasher::new();
        self.hash(&mut hasher);
        let h = hasher.finish();
        DomNodeHash { inner: h }
    }

    /// Calculates a structural hash for DOM reconciliation that ignores text content.
    ///
    /// This hash is used for matching nodes across DOM frames where the text content
    /// may have changed (e.g., contenteditable text being edited). It hashes:
    /// - Node type discriminant (but NOT the text content for Text nodes)
    /// - IDs and classes
    /// - Attributes (but NOT contenteditable state which may change with focus)
    /// - Callback events and types
    ///
    /// This allows a Text("Hello") node to match Text("Hello World") during reconciliation,
    /// preserving cursor position and selection state.
    #[must_use]
    pub fn calculate_structural_hash(&self) -> DomNodeHash {
        use core::hash::{Hasher, Hasher as StdHasher};

        let mut hasher = crate::hash::DefaultHasher::new();

        // Hash node type discriminant only, not content
        // This means Text("A") and Text("B") have the same structural hash
        mem::discriminant(&self.node_type).hash(&mut hasher);

        // For VirtualView nodes, hash the callback to distinguish different virtualized views
        if self.node_type == NodeType::VirtualView {
            if let Some(ext) = self.extra.as_ref() {
                if let Some(vv) = ext.virtual_view.as_ref() {
                    vv.hash(&mut hasher);
                }
            }
        }

        // For Image nodes, hash the image reference to distinguish different images.
        // For callback images, hash the callback function pointer and RefAny type ID
        // instead of the heap pointer, so that the same callback produces the same
        // structural hash across frames (the heap pointer differs each frame because
        // ImageRef::new() does Box::into_raw(Box::new(...))).
        if let NodeType::Image(ref img_ref) = self.node_type {
            match img_ref.get_data() {
                crate::resources::DecodedImage::Callback(cb) => {
                    // Hash callback function pointer (stable across frames)
                    cb.callback.cb.hash(&mut hasher);
                    // Hash RefAny type ID (not instance pointer)
                    cb.refany.get_type_id().hash(&mut hasher);
                }
                _ => {
                    // Raw images / GL textures: hash normally (pointer identity)
                    img_ref.hash(&mut hasher);
                }
            }
        }

        // Hash IDs and classes - these are structural and shouldn't change
        // (They are now stored as AttributeType::Id / AttributeType::Class in attributes)
        for attr in self.attributes().as_ref() {
            match attr {
                AttributeType::Id(s) => {
                    0u8.hash(&mut hasher);
                    s.as_str().hash(&mut hasher);
                }
                AttributeType::Class(s) => {
                    1u8.hash(&mut hasher);
                    s.as_str().hash(&mut hasher);
                }
                _ => {}
            }
        }

        // Hash other attributes - but skip contenteditable since that might change
        // Also skip Id/Class since they were already hashed above
        for attr in self.attributes().as_ref() {
            if !matches!(
                attr,
                AttributeType::ContentEditable(_) | AttributeType::Id(_) | AttributeType::Class(_)
            ) {
                attr.hash(&mut hasher);
            }
        }

        // Hash callback events (not the actual callback function pointers)
        for callback in self.callbacks.as_ref() {
            callback.event.hash(&mut hasher);
        }

        let h = hasher.finish();
        DomNodeHash { inner: h }
    }

    #[inline]
    #[must_use]
    pub const fn with_tab_index(mut self, tab_index: TabIndex) -> Self {
        self.set_tab_index(tab_index);
        self
    }
    /// Builder method to set contenteditable and return self.
    ///
    /// # Arguments
    ///
    /// * `contenteditable` - Boolean flag controlling `contenteditable` (`true` or `false`).
    ///
    /// # Returns
    ///
    /// Updated `NodeData` with `contenteditable` configured, allowing chained builder calls.
    #[inline]
    #[must_use]
    pub const fn with_contenteditable(mut self, contenteditable: bool) -> Self {
        self.set_contenteditable(contenteditable);
        self
    }
    #[inline]
    #[must_use]
    pub fn with_node_type(mut self, node_type: NodeType) -> Self {
        self.set_node_type(node_type);
        self
    }
    #[inline]
    #[must_use]
    pub fn with_callback<C: Into<CoreCallback>>(
        mut self,
        event: EventFilter,
        data: RefAny,
        callback: C,
    ) -> Self {
        self.add_callback(event, data, callback);
        self
    }
    #[inline]
    #[must_use]
    pub fn with_dataset(mut self, data: OptionRefAny) -> Self {
        self.set_dataset(data);
        self
    }
    #[inline]
    #[must_use]
    pub fn with_ids_and_classes(mut self, ids_and_classes: IdOrClassVec) -> Self {
        self.set_ids_and_classes(ids_and_classes);
        self
    }
    #[inline]
    #[must_use]
    pub fn with_callbacks(mut self, callbacks: CoreCallbackDataVec) -> Self {
        self.callbacks = callbacks;
        self
    }
    /// Legacy: builder-form of `set_css_props`. Each `CssPropertyWithConditions`
    /// becomes a single-declaration rule at `rule_priority::INLINE`.
    /// Prefer `with_style(Css)` for new code.
    #[inline]
    #[must_use]
    pub fn with_css_props(mut self, css_props: CssPropertyWithConditionsVec) -> Self {
        self.style = css_props.into();
        self
    }
    /// Builder-form of `set_style`.
    #[inline]
    #[must_use]
    pub fn with_style(mut self, style: azul_css::css::Css) -> Self {
        self.style = style;
        self
    }

    /// Assigns a stable key to this node for reconciliation.
    ///
    /// This is crucial for performance and correct state preservation when
    /// lists of items change order or items are inserted/removed. Without keys,
    /// the reconciliation algorithm falls back to hash-based matching.
    ///
    /// # Example
    /// ```rust
    /// # use azul_core::dom::NodeData;
    /// NodeData::create_div().with_key("user-avatar-123");
    /// ```
    #[inline]
    #[must_use]
    pub fn with_key<K: Hash>(mut self, key: K) -> Self {
        self.set_key(key);
        self
    }

    /// Sets a callback invoked during reconciliation to transfer state from a previous frame's dataset to the new node's dataset when their runtime types match.
    ///
    /// # Arguments
    ///
    /// * `callback` - Callback of type `DatasetMergeCallback` invoked by `NodeData::with_merge_callback` (`DatasetMergeCallback` callback wrapper).
    ///
    /// # Returns
    ///
    /// Updated `NodeData` with `merge callback` configured, allowing chained builder calls.
    #[inline]
    #[must_use]
    pub fn with_merge_callback<C: Into<DatasetMergeCallback>>(mut self, callback: C) -> Self {
        self.set_merge_callback(callback);
        self
    }

    /// Parse and set CSS styles with full selector support.
    ///
    /// This is the unified API for setting inline CSS on a node. It supports:
    /// - Simple properties: `color: red; font-size: 14px;`
    /// - Pseudo-selectors: `:hover { background: blue; }`
    /// - @-rules: `@os linux { font-size: 14px; }`
    /// - Nesting: `@os linux { font-size: 14px; :hover { color: red; }}`
    ///
    /// # Examples
    /// ```rust
    /// # use azul_core::dom::NodeData;
    /// NodeData::create_div().with_css(
    ///     "
    ///     color: blue;
    ///     :hover { color: red; }
    ///     @os linux { font-size: 14px; }
    /// ",
    /// );
    /// ```
    #[cfg(feature = "css_parser")]
    pub fn set_css(&mut self, style: &str) {
        // Parse via Css::parse_inline so the inline path goes through the same
        // selector + nesting machinery as author CSS. Rules are tagged
        // `rule_priority::INLINE` and appended to whatever this node already has;
        // a `:hover { .. }` block becomes a rule under a `:hover` condition (the
        // cascade reads a node's own style by its conditions).
        let parsed = azul_css::css::Css::parse_inline(style);
        let mut current: azul_css::css::CssRuleBlockVec = Vec::new().into();
        mem::swap(&mut current, &mut self.style.rules);
        let mut v = current.into_library_owned_vec();
        v.extend(parsed.rules.into_library_owned_vec());
        self.style.rules = v.into();
    }

    /// Builder method for `set_css`
    #[must_use]
    #[cfg(feature = "css_parser")]
    pub fn with_css(mut self, style: &str) -> Self {
        self.set_css(style);
        self
    }

    #[inline]
    #[must_use]
    pub const fn swap_with_default(&mut self) -> Self {
        let mut s = Self::create_div();
        mem::swap(&mut s, self);
        s
    }

    #[inline]
    #[must_use]
    pub fn copy_special(&self) -> Self {
        Self {
            node_type: self.node_type.to_library_owned_nodetype(),
            style: self.style.clone(),
            callbacks: self.callbacks.clone(),
            flags: self.flags,
            accessibility: self.accessibility.clone(),
            extra: self.extra.clone(),
            fluent_args: self.fluent_args.clone(),
        }
    }

    /// Like [`copy_special`], but MOVES the inline `style` and the `extra` (`NodeDataExt`)
    /// box out of `self` into the returned copy instead of cloning them.
    ///
    /// Both the derived `Clone` for the `CssProperty` values inside `style` AND the derived
    /// `Clone` for `Box<NodeDataExt>` (which transitively clones an `AttributeTypeVec` of
    /// `AzString`s, menus, etc.) lower to indirect-jump jump tables that remill mis-lifts on
    /// the web backend: the mis-lifted clone reads/writes wrong-sized data, which on the
    /// stack clobbers the adjacent `style` temporary inside `copy_special` and produces a
    /// "memory access out of bounds" later in the cascade (`StyledDom::create` → `restyle`'s
    /// inheritance loop reads the corrupted `style`). Native builds are unaffected.
    ///
    /// `convert_dom_into_compact_dom` consumes the `Dom`, so moving these fields out is sound:
    /// `copy_special` then clones an EMPTY style + `None` extra (no broken clone runs), and we
    /// restore the moved-out values afterward. Mirrors the pre-existing `style`-only fix.
    pub(crate) fn copy_special_moving_complex(&mut self) -> Self {
        // WEB-LIFT (2026-06-03): `copy_special`'s `to_library_owned_nodetype()` RECONSTRUCTS the
        // node_type (Text/Image arms clone the boxed AzString + rebuild the variant); the lifted
        // sret store of that data-bearing variant DROPS the whole thing (disc 177->0 AND the box
        // ptr -> styled_dom text node_type = all-zero, box LOST). Earlier attempts to fix this
        // "trapped" — but that was the missing `-C target-feature=-lse` build flag (LSE atomics
        // remill can't lift), NOT this code. With -lse + the fork remill, MOVE the node_type out
        // bitwise instead of reconstructing it: transfers the ORIGINAL box (preserving disc + the
        // AzString) with no clone. The Dom is consumed by convert_dom_into_compact_dom so moving is
        // sound; self.node_type becomes Div (no heap) -> dropped trivially. ptr::write avoids
        // dropping copy's placeholder Div (whose auto-Drop disc-match could mis-lift).
        let taken_style = mem::take(&mut self.style);
        let taken_extra = self.extra.take();
        let taken_node_type = mem::replace(&mut self.node_type, NodeType::Div);
        // The handlers, the accessibility info and the translation arguments
        // move as well, the same way: `copy_special` then clones an empty
        // list and two `None`s. Cloned, every handler's data was shared once
        // more (its count raised) and released again when the consumed `Dom`
        // was dropped, and the two boxes were copied whole: three clone and
        // drop pairs per label of a map, 19,000 per render.
        let taken_callbacks =
            mem::replace(&mut self.callbacks, CoreCallbackDataVec::from_const_slice(&[]));
        let taken_accessibility = self.accessibility.take();
        let taken_fluent_args = self.fluent_args.take();
        let mut copy = self.copy_special();
        // SAFETY: `&raw mut copy.node_type` is aligned and points at an initialized
        // `NodeType` (the placeholder `Div` that `copy_special` reconstructed from
        // `self.node_type`, which we replaced with `NodeType::Div` above). `ptr::write`
        // overwrites it WITHOUT running its `Drop` — this is deliberate (the Drop
        // mis-lifts on the web backend) and leaks nothing, because the overwritten
        // value is a heap-free `Div`. Kept unsafe (not a plain `=` assignment)
        // specifically to skip that Drop.
        unsafe {
            core::ptr::write(&raw mut copy.node_type, taken_node_type);
        }
        copy.style = taken_style;
        copy.extra = taken_extra;
        copy.callbacks = taken_callbacks;
        copy.accessibility = taken_accessibility;
        copy.fluent_args = taken_fluent_args;
        copy
    }

    /// Returns `true` if this node can receive keyboard focus via `TabIndex`, focus callbacks, form controls, links, or `contenteditable`.
    ///
    /// # Returns
    ///
    /// `true` if the condition holds, or `false` otherwise.
    #[must_use]
    pub fn is_focusable(&self) -> bool {
        // Inherently focusable elements per HTML spec
        if matches!(
            self.node_type,
            NodeType::A
                | NodeType::Button
                | NodeType::Input
                | NodeType::Select
                | NodeType::TextArea
        ) {
            return true;
        }
        // Contenteditable elements are implicitly focusable (W3C spec)
        if self.is_contenteditable() {
            return true;
        }
        // Element is focusable if it has a tab index or any focus-related callback
        self.get_tab_index().is_some()
            || self
                .get_callbacks()
                .iter()
                .any(|cb| cb.event.is_focus_callback())
    }

    /// Returns true if this element has "activation behavior" per HTML5 spec.
    ///
    /// Elements with activation behavior can be activated via Enter or Space key
    /// when focused, which generates a synthetic click event.
    ///
    /// Per HTML5 spec, elements with activation behavior include:
    /// - Button elements
    /// - Input elements (submit, button, reset, checkbox, radio)
    /// - Anchor elements with href
    /// - Any element with a click callback (implicit activation)
    ///
    /// See: <https://html.spec.whatwg.org/multipage/interaction.html#activation-behavior>
    #[must_use]
    pub fn has_activation_behavior(&self) -> bool {
        use crate::events::{EventFilter, HoverEventFilter};

        // Inherently activatable elements per HTML spec
        if matches!(self.node_type, NodeType::A | NodeType::Button) {
            return true;
        }

        // Check for click callback (most common case for Azul)
        // In Azul, "click" is typically LeftMouseUp
        // `Click` is the activation filter; MouseUp / LeftMouseUp stay
        // recognised so a widget that still listens for a raw release (a
        // drag-release, or code predating `On::Click`) is still activatable
        // from the keyboard and from assistive technology.
        let has_click_callback = self.get_callbacks().iter().any(|cb| {
            matches!(
                cb.event,
                EventFilter::Hover(
                    HoverEventFilter::Click
                        | HoverEventFilter::MouseUp
                        | HoverEventFilter::LeftMouseUp
                )
            )
        });

        if has_click_callback {
            return true;
        }

        // Check accessibility role for button-like elements
        if let Some(ref accessibility) = self.accessibility {
            use crate::a11y::AccessibilityRole;
            match accessibility.role {
                AccessibilityRole::PushButton  // Button
                | AccessibilityRole::Link
                | AccessibilityRole::CheckButton  // Checkbox
                | AccessibilityRole::Switch
                | AccessibilityRole::RadioButton  // Radio
                | AccessibilityRole::MenuItem
                | AccessibilityRole::PageTab  // Tab
                => return true,
                _ => {}
            }
        }

        false
    }

    /// Returns true if this element is currently activatable.
    ///
    /// An element is activatable if it has activation behavior AND is not disabled.
    /// This checks for common disability patterns (aria-disabled, disabled attribute).
    #[must_use]
    pub fn is_activatable(&self) -> bool {
        if !self.has_activation_behavior() {
            return false;
        }

        // Check for disabled state in accessibility info
        if let Some(ref accessibility) = self.accessibility {
            // Check if explicitly marked as unavailable
            if accessibility
                .states
                .as_ref()
                .iter()
                .any(|s| matches!(s, AccessibilityState::Unavailable))
            {
                return false;
            }
        }

        // Not disabled, so activatable
        true
    }

    /// Returns the tab index for this element.
    ///
    /// Tab index determines keyboard navigation order:
    /// - `None`: Not in tab order (unless naturally focusable)
    /// - `Some(-1)`: Focusable programmatically but not via Tab
    /// - `Some(0)`: In natural tab order
    /// - `Some(n > 0)`: In tab order with priority n (higher = later)
    #[must_use]
    pub fn get_effective_tabindex(&self) -> Option<i32> {
        self.flags.get_tab_index().map_or_else(
            || {
                if self
                    .get_callbacks()
                    .iter()
                    .any(|cb| cb.event.is_focus_callback())
                {
                    Some(0)
                } else {
                    None
                }
            },
            |tab_idx| match tab_idx {
                TabIndex::Auto => Some(0),
                TabIndex::OverrideInParent(n) => Some(i32::try_from(n).unwrap_or(i32::MAX)),
                TabIndex::NoKeyboardFocus => Some(-1),
            },
        )
    }

    /// Returns the accessible label for this node.
    ///
    /// Priority: `aria-label` attribute > `alt` attribute > `title` attribute > None.
    /// Does NOT include child text — the caller should collect that separately
    /// using the DOM hierarchy.
    #[must_use]
    pub fn get_accessible_label(&self) -> Option<&str> {
        for attr in self.attributes().as_ref() {
            if let AttributeType::AriaLabel(s) = attr {
                return Some(s.as_str());
            }
        }
        for attr in self.attributes().as_ref() {
            match attr {
                AttributeType::Alt(s) | AttributeType::Title(s) => return Some(s.as_str()),
                _ => {}
            }
        }
        None
    }

    /// Returns the accessible value for this node.
    ///
    /// Priority: `value` attribute > None.
    /// For text inputs, this is the input's current value.
    #[must_use]
    pub fn get_accessible_value(&self) -> Option<&str> {
        for attr in self.attributes().as_ref() {
            if let AttributeType::Value(s) = attr {
                return Some(s.as_str());
            }
        }
        None
    }

    /// Whether this node asked to take focus when it mounts - when its
    /// window first shows it or a rebuilt DOM adds it (the `autofocus`
    /// attribute).
    #[must_use]
    pub fn has_autofocus(&self) -> bool {
        self.attributes()
            .as_ref()
            .iter()
            .any(|a| matches!(a, AttributeType::Autofocus))
    }

    /// Returns the placeholder text for this node.
    #[must_use]
    pub fn get_placeholder(&self) -> Option<&str> {
        for attr in self.attributes().as_ref() {
            if let AttributeType::Placeholder(s) = attr {
                return Some(s.as_str());
            }
        }
        None
    }

    pub fn get_virtual_view_node(&mut self) -> Option<&mut VirtualViewNode> {
        self.extra.as_mut()?.virtual_view.as_mut()
    }

    #[must_use]
    pub fn get_virtual_view_node_ref(&self) -> Option<&VirtualViewNode> {
        self.extra.as_ref()?.virtual_view.as_ref()
    }

    /// States the VERSION of what this node's `VirtualView` shows: a number the app changes
    /// whenever the view's callback would build another DOM (its data, its scroll window,
    /// anything it reads).
    ///
    /// A rebuild of the DOM around the view (the layout callback ran again: a panel opened,
    /// a selection changed) renders every view again by default - the engine cannot know
    /// what a view's callback reads. A view whose node comes back with the same callback and
    /// the SAME version is kept instead: its callback is not invoked, its document is not
    /// styled, reconciled or laid out again and keeps its display list. Its box, the styles
    /// it inherits from its host and a light / dark switch are still followed, and an
    /// explicit re-render (`update_virtual_view`, `trigger_virtual_view_rerender`) or a
    /// scroll past the rendered window renders it as before. A node without a version (the
    /// default) is rendered again by every rebuild. Does nothing on a node that is no view.
    #[inline]
    pub fn set_virtual_view_version(&mut self, version: u64) {
        if let Some(view) = self.get_virtual_view_node() {
            view.version = Some(version);
        }
    }

    /// Builder form of [`Self::set_virtual_view_version`].
    #[inline]
    #[must_use]
    pub fn with_virtual_view_version(mut self, version: u64) -> Self {
        self.set_virtual_view_version(version);
        self
    }

    pub fn get_render_image_callback_node(
        &mut self,
    ) -> Option<(&mut CoreImageCallback, ImageRefHash)> {
        match &mut self.node_type {
            NodeType::Image(ref mut img) => {
                let hash = image_ref_get_hash(img.as_ref());
                img.as_mut().get_image_callback_mut().map(|r| (r, hash))
            }
            _ => None,
        }
    }

    pub fn debug_print_start(
        &self,
        css_cache: &CssPropertyCache,
        node_id: &NodeId,
        node_state: &StyledNodeState,
    ) -> String {
        let html_type = self.node_type.get_path();
        let attributes_string = node_data_to_string(self);
        let style = css_cache.get_computed_css_style_string(self, node_id, node_state);
        format!(
            "<{} data-az-node-id=\"{}\" {} {style}>",
            html_type,
            node_id.index(),
            attributes_string,
            style = if style.trim().is_empty() {
                String::new()
            } else {
                format!("style=\"{style}\"")
            }
        )
    }

    /// Formats the closing HTML tag string for debug tree printing (for example `"</div>"`).
    ///
    /// # Returns
    ///
    /// Computed `String` result (for example `"Hello"`).
    #[must_use]
    pub fn debug_print_end(&self) -> String {
        let html_type = self.node_type.get_path();
        format!("</{html_type}>")
    }
}

impl crate::events::ActivationBehavior for NodeData {
    fn has_activation_behavior(&self) -> bool {
        Self::has_activation_behavior(self)
    }

    fn is_activatable(&self) -> bool {
        Self::is_activatable(self)
    }
}

impl crate::events::Focusable for NodeData {
    fn get_tabindex(&self) -> Option<i32> {
        self.get_effective_tabindex()
    }

    fn is_focusable(&self) -> bool {
        Self::is_focusable(self)
    }

    fn is_naturally_focusable(&self) -> bool {
        matches!(
            self.node_type,
            NodeType::A
                | NodeType::Button
                | NodeType::Input
                | NodeType::Select
                | NodeType::TextArea
        )
    }
}

/// A unique, runtime-generated identifier for a single `Dom` instance.
#[derive(Debug, Copy, Clone, PartialEq, Eq, Ord, PartialOrd, Hash)]
#[repr(C)]
pub struct DomId {
    /// Zero-based numeric identifier distinguishing root and `VirtualView` DOM trees (`0` = root).
    pub inner: usize,
}

impl fmt::Display for DomId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}", self.inner)
    }
}

impl DomId {
    pub const ROOT_ID: Self = Self { inner: 0 };
}

impl Default for DomId {
    fn default() -> Self {
        Self::ROOT_ID
    }
}

impl_option!(
    DomId,
    OptionDomId,
    [Debug, Copy, Clone, PartialEq, Eq, PartialOrd, Ord, Hash]
);

impl_vec!(
    DomId,
    DomIdVec,
    DomIdVecDestructor,
    DomIdVecDestructorType,
    DomIdVecSlice,
    OptionDomId
);
impl_vec_debug!(DomId, DomIdVec);
impl_vec_clone!(DomId, DomIdVec, DomIdVecDestructor);
impl_vec_partialeq!(DomId, DomIdVec);
impl_vec_partialord!(DomId, DomIdVec);

/// A UUID for a DOM node within a `LayoutWindow`.
#[derive(Debug, Copy, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
#[repr(C)]
pub struct DomNodeId {
    /// The ID of the `Dom` this node belongs to.
    pub dom: DomId,
    /// The hierarchical ID of the node within its `Dom`.
    pub node: NodeHierarchyItemId,
}

impl_option!(
    DomNodeId,
    OptionDomNodeId,
    [Debug, Copy, Clone, PartialEq, Eq, PartialOrd, Ord, Hash]
);

impl_vec!(
    DomNodeId,
    DomNodeIdVec,
    DomNodeIdVecDestructor,
    DomNodeIdVecDestructorType,
    DomNodeIdVecSlice,
    OptionDomNodeId
);
impl_vec_debug!(DomNodeId, DomNodeIdVec);
impl_vec_clone!(DomNodeId, DomNodeIdVec, DomNodeIdVecDestructor);
impl_vec_partialeq!(DomNodeId, DomNodeIdVec);
impl_vec_partialord!(DomNodeId, DomNodeIdVec);

// "A list of nodes, or none given" - the `candidates` of
// `SpatialNavigationSearchOptions`, where an EMPTY list (find nothing) and NO
// list (search the container) mean different things.
impl_option!(
    DomNodeIdVec,
    OptionDomNodeIdVec,
    copy = false,
    [Debug, Clone, PartialEq, PartialOrd]
);

impl DomNodeId {
    pub const ROOT: Self = Self {
        dom: DomId::ROOT_ID,
        node: NodeHierarchyItemId::NONE,
    };
}

/// The document model, similar to HTML. This is a create-only structure, you don't actually read
/// anything back from it. It's designed for ease of construction.
///
/// This is the "slow" tree-based DOM. For bulk construction (XML parsing),
/// use `FastDom` which builds flat arenas directly and skips the tree->arena conversion.
#[repr(C)]
#[derive(PartialEq, Clone)]
pub struct Dom {
    /// The data for the root node of this DOM (or sub-DOM).
    pub root: NodeData,
    /// The children of this DOM node.
    pub children: DomVec,
    /// Ordered list of CSS stylesheets applied to this DOM subtree during styling (later entries take precedence).
    pub css: azul_css::css::CssVec,
    /// Cached descendant node count maintained by `fixup_children_estimated` for fast pre-allocation during styling and layout.
    // Tracks the number of sub-children of the current children, so that
    // the `Dom` can be converted into a `CompactDom`.
    //
    // AUDIT: this is a cached count that MUST equal the recursive
    // `1-per-descendant` total of `children`. The builder methods
    // (`add_child` / `set_children` / `with_child*` / `FromIterator`) keep it in
    // sync, but `children` is a public field — mutating it directly desyncs this
    // counter. A too-small value makes `convert_dom_into_compact_dom` under-allocate
    // its arenas and panic on out-of-bounds writes. Call
    // `fixup_children_estimated()` after any direct `children` mutation;
    // `StyledDom::new` already does so as a safety net. Debug builds assert
    // consistency in the builder methods (see `recompute_estimated_total_children`).
    pub estimated_total_children: usize,
}

/// CSS stylesheet associated with a specific node ID in the flat arena.
///
/// In the tree DOM, each node carries its own `css` field. In the flat arena,
/// we record which node a stylesheet scopes to (e.g. for `<style>` tags
/// in different parts of the document).
#[repr(C)]
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd)]
pub struct CssWithNodeId {
    /// 1-based encoded `NodeId` (0 = root / global scope).
    pub node_id: usize,
    /// The CSS stylesheet.
    pub css: azul_css::css::Css,
}

impl_vec!(
    CssWithNodeId,
    CssWithNodeIdVec,
    CssWithNodeIdVecDestructor,
    CssWithNodeIdVecDestructorType,
    CssWithNodeIdVecSlice,
    OptionCssWithNodeId
);
impl_option!(
    CssWithNodeId,
    OptionCssWithNodeId,
    copy = false,
    [Debug, Clone, PartialEq, Eq, PartialOrd]
);
impl_vec_clone!(CssWithNodeId, CssWithNodeIdVec, CssWithNodeIdVecDestructor);
impl_vec_mut!(CssWithNodeId, CssWithNodeIdVec);
impl_vec_debug!(CssWithNodeId, CssWithNodeIdVec);
impl_vec_partialord!(CssWithNodeId, CssWithNodeIdVec);
impl_vec_partialeq!(CssWithNodeId, CssWithNodeIdVec);

/// Arena-based DOM for bulk construction (e.g. XML/XHTML parsing).
/// The hierarchy and node data are stored in two parallel flat vectors,
/// skipping the tree→arena conversion step entirely.
///
/// Use `FastDom::into_dom()` to convert to a tree-based `Dom` if needed.
/// `StyledDom::create_from_fast_dom()` consumes this directly without conversion.
#[repr(C)]
#[derive(Debug, Clone, PartialEq, PartialOrd)]
pub struct FastDom {
    /// Flat arena of parent/child/sibling relationships.
    pub node_hierarchy: crate::styled_dom::NodeHierarchyItemVec,
    /// Flat arena of node data, parallel to `node_hierarchy`.
    pub node_data: NodeDataVec,
    /// CSS stylesheets with the node ID they scope to.
    pub css: CssWithNodeIdVec,
}

// Manual Eq/Hash/Ord impls that skip the transient `css` field,
// since CssVec does not implement Eq/Hash/Ord.
impl Eq for Dom {}

impl Hash for Dom {
    fn hash<H: Hasher>(&self, state: &mut H) {
        self.root.hash(state);
        self.children.hash(state);
        self.estimated_total_children.hash(state);
    }
}

// PartialOrd delegates to the field-wise Ord so the two never diverge.
impl PartialOrd for Dom {
    fn partial_cmp(&self, other: &Self) -> Option<core::cmp::Ordering> {
        Some(self.cmp(other))
    }
}
impl Ord for Dom {
    fn cmp(&self, other: &Self) -> core::cmp::Ordering {
        self.root
            .cmp(&other.root)
            .then_with(|| self.children.cmp(&other.children))
            .then_with(|| {
                self.estimated_total_children
                    .cmp(&other.estimated_total_children)
            })
    }
}

impl_option!(
    Dom,
    OptionDom,
    copy = false,
    [Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash]
);

impl_vec!(
    Dom,
    DomVec,
    DomVecDestructor,
    DomVecDestructorType,
    DomVecSlice,
    OptionDom
);
impl_vec_clone!(Dom, DomVec, DomVecDestructor);
impl_vec_mut!(Dom, DomVec);
impl_vec_debug!(Dom, DomVec);
impl_vec_partialord!(Dom, DomVec);
impl_vec_ord!(Dom, DomVec);
impl_vec_partialeq!(Dom, DomVec);
impl_vec_eq!(Dom, DomVec);
impl_vec_hash!(Dom, DomVec);

/// An empty `<body>` DOM. Used as the safe fallback return value when a layout
/// callback cannot produce a DOM (e.g. a foreign-language binding's trampoline
/// raised, or an app-data downcast failed). `StyledDom` is the post-cascade
/// CSSOM; layout callbacks return an un-cascaded `Dom`, so an empty body is the
/// natural "nothing to show" default.
impl Default for Dom {
    fn default() -> Self {
        Self::create_body()
    }
}

impl Dom {
    // ----- DOM CONSTRUCTORS

    /// Creates an empty DOM with a given `NodeType`. Doesn't allocate until
    /// you add at least one child node.
    ///
    /// # Arguments
    ///
    /// * `node_type` - Node type parameter (`NodeType`, passed as `NodeType`).
    ///
    /// # Returns
    ///
    /// A new `Dom` instance initialized via `create_node` (for example `Dom::create_node(...)`).
    #[inline]
    #[must_use]
    pub fn create_node(node_type: NodeType) -> Self {
        Self {
            root: NodeData::create_node(node_type),
            children: Vec::new().into(),
            css: Vec::new().into(),
            estimated_total_children: 0,
        }
    }
    /// Creates a single-node `Dom` wrapping a preconfigured `NodeData`.
    ///
    /// # Arguments
    ///
    /// * `node_data` - Node data parameter (`NodeData`, passed as `NodeData`).
    ///
    /// # Returns
    ///
    /// A new `Dom` instance initialized via `create_from_data` (for example `Dom::create_from_data(...)`).
    #[inline]
    #[must_use]
    pub fn create_from_data(node_data: NodeData) -> Self {
        Self {
            root: node_data,
            children: Vec::new().into(),
            css: Vec::new().into(),
            estimated_total_children: 0,
        }
    }

    // Document Structure Elements

    /// Creates the root `<html>` document element.
    ///
    /// # Returns
    ///
    /// A new `Dom` instance initialized via `create_html` (for example `Dom::create_html(...)`).
    #[inline]
    #[must_use]
    pub const fn create_html() -> Self {
        Self {
            root: NodeData::create_node(NodeType::Html),
            children: DomVec::from_const_slice(&[]),
            css: azul_css::css::CssVec::from_const_slice(&[]),
            estimated_total_children: 0,
        }
    }

    /// Creates a `<head>` document metadata element.
    ///
    /// # Returns
    ///
    /// A new `Dom` instance initialized via `create_head` (for example `Dom::create_head(...)`).
    #[inline]
    #[must_use]
    pub const fn create_head() -> Self {
        Self {
            root: NodeData::create_node(NodeType::Head),
            children: DomVec::from_const_slice(&[]),
            css: azul_css::css::CssVec::from_const_slice(&[]),
            estimated_total_children: 0,
        }
    }

    /// Creates a root `<body>` DOM element.
    ///
    /// # Returns
    ///
    /// A new `Dom` instance initialized via `create_body` (for example `Dom::create_body(...)`).
    #[inline]
    #[must_use]
    pub const fn create_body() -> Self {
        Self {
            root: NodeData::create_node(NodeType::Body),
            children: DomVec::from_const_slice(&[]),
            css: azul_css::css::CssVec::from_const_slice(&[]),
            estimated_total_children: 0,
        }
    }

    /// Creates an empty `<div>` block container element.
    ///
    /// # Returns
    ///
    /// A new `Dom` instance initialized via `create_div` (for example `Dom::create_div(...)`).
    #[inline]
    #[must_use]
    pub const fn create_div() -> Self {
        Self {
            root: NodeData::create_node(NodeType::Div),
            children: DomVec::from_const_slice(&[]),
            css: azul_css::css::CssVec::from_const_slice(&[]),
            estimated_total_children: 0,
        }
    }

    // Semantic Structure Elements

    /// Creates an `<article>` self-contained content element.
    ///
    /// # Returns
    ///
    /// A new `Dom` instance initialized via `create_article` (for example `Dom::create_article(...)`).
    #[inline]
    #[must_use]
    pub const fn create_article() -> Self {
        Self {
            root: NodeData::create_node(NodeType::Article),
            children: DomVec::from_const_slice(&[]),
            css: azul_css::css::CssVec::from_const_slice(&[]),
            estimated_total_children: 0,
        }
    }

    /// Creates a `<section>` thematic grouping element.
    ///
    /// # Returns
    ///
    /// A new `Dom` instance initialized via `create_section` (for example `Dom::create_section(...)`).
    #[inline]
    #[must_use]
    pub const fn create_section() -> Self {
        Self {
            root: NodeData::create_node(NodeType::Section),
            children: DomVec::from_const_slice(&[]),
            css: azul_css::css::CssVec::from_const_slice(&[]),
            estimated_total_children: 0,
        }
    }

    /// Creates a `<nav>` navigation section element.
    ///
    /// # Returns
    ///
    /// A new `Dom` instance initialized via `create_nav` (for example `Dom::create_nav(...)`).
    #[inline]
    #[must_use]
    pub const fn create_nav() -> Self {
        Self {
            root: NodeData::create_node(NodeType::Nav),
            children: DomVec::from_const_slice(&[]),
            css: azul_css::css::CssVec::from_const_slice(&[]),
            estimated_total_children: 0,
        }
    }

    /// Creates an `<aside>` complementary content element.
    ///
    /// # Returns
    ///
    /// A new `Dom` instance initialized via `create_aside` (for example `Dom::create_aside(...)`).
    #[inline]
    #[must_use]
    pub const fn create_aside() -> Self {
        Self {
            root: NodeData::create_node(NodeType::Aside),
            children: DomVec::from_const_slice(&[]),
            css: azul_css::css::CssVec::from_const_slice(&[]),
            estimated_total_children: 0,
        }
    }

    /// Creates a `<header>` introductory or navigation section element.
    ///
    /// # Returns
    ///
    /// A new `Dom` instance initialized via `create_header` (for example `Dom::create_header(...)`).
    #[inline]
    #[must_use]
    pub const fn create_header() -> Self {
        Self {
            root: NodeData::create_node(NodeType::Header),
            children: DomVec::from_const_slice(&[]),
            css: azul_css::css::CssVec::from_const_slice(&[]),
            estimated_total_children: 0,
        }
    }

    /// Creates a `<footer>` section footer element.
    ///
    /// # Returns
    ///
    /// A new `Dom` instance initialized via `create_footer` (for example `Dom::create_footer(...)`).
    #[inline]
    #[must_use]
    pub const fn create_footer() -> Self {
        Self {
            root: NodeData::create_node(NodeType::Footer),
            children: DomVec::from_const_slice(&[]),
            css: azul_css::css::CssVec::from_const_slice(&[]),
            estimated_total_children: 0,
        }
    }

    /// Creates a `<main>` primary content element (use at most one per page).
    ///
    /// # Returns
    ///
    /// A new `Dom` instance initialized via `create_main` (for example `Dom::create_main(...)`).
    #[inline]
    #[must_use]
    pub const fn create_main() -> Self {
        Self {
            root: NodeData::create_node(NodeType::Main),
            children: DomVec::from_const_slice(&[]),
            css: azul_css::css::CssVec::from_const_slice(&[]),
            estimated_total_children: 0,
        }
    }

    /// Creates a `<figure>` element for self-contained content such as diagrams or code listings.
    ///
    /// # Returns
    ///
    /// A new `Dom` instance initialized via `create_figure` (for example `Dom::create_figure(...)`).
    #[inline]
    #[must_use]
    pub const fn create_figure() -> Self {
        Self {
            root: NodeData::create_node(NodeType::Figure),
            children: DomVec::from_const_slice(&[]),
            css: azul_css::css::CssVec::from_const_slice(&[]),
            estimated_total_children: 0,
        }
    }

    /// Creates a `<figcaption>` caption element for `<figure>`.
    ///
    /// # Returns
    ///
    /// A new `Dom` instance initialized via `create_figcaption` (for example `Dom::create_figcaption(...)`).
    #[inline]
    #[must_use]
    pub const fn create_figcaption() -> Self {
        Self {
            root: NodeData::create_node(NodeType::FigCaption),
            children: DomVec::from_const_slice(&[]),
            css: azul_css::css::CssVec::from_const_slice(&[]),
            estimated_total_children: 0,
        }
    }

    // Interactive Elements

    /// Creates a details disclosure element without accessibility information.
    ///
    /// Prefer `create_details` so that screen readers announce the disclosure widget's purpose.
    ///
    /// # Returns
    ///
    /// A new `Dom` instance initialized via `create_details_no_a11y` (for example `Dom::create_details_no_a11y(...)`).
    #[inline]
    #[must_use]
    pub const fn create_details_no_a11y() -> Self {
        Self {
            root: NodeData::create_node(NodeType::Details),
            children: DomVec::from_const_slice(&[]),
            css: azul_css::css::CssVec::from_const_slice(&[]),
            estimated_total_children: 0,
        }
    }

    /// Creates a `<details>` disclosure element with accessibility metadata `aria` (should contain a `<summary>`).
    ///
    /// # Arguments
    ///
    /// * `aria` - Aria parameter (`SmallAriaInfo`, passed as `SmallAriaInfo`).
    ///
    /// # Returns
    ///
    /// A new `Dom` instance initialized via `create_details` (for example `Dom::create_details(...)`).
    #[inline]
    #[allow(clippy::needless_pass_by_value)] // owned azul C-ABI value taken by value (FFI ownership-transfer convention)
    #[must_use]
    pub fn create_details(aria: SmallAriaInfo) -> Self {
        Self::create_details_no_a11y().with_accessibility_info(aria.to_full_info())
    }

    /// Creates an empty summary element for details without accessibility information.
    ///
    /// Prefer `create_summary` so that screen readers can announce the disclosure heading.
    ///
    /// # Returns
    ///
    /// A new `Dom` instance initialized via `create_summary_no_a11y` (for example `Dom::create_summary_no_a11y(...)`).
    #[inline]
    #[must_use]
    pub const fn create_summary_no_a11y() -> Self {
        Self {
            root: NodeData::create_node(NodeType::Summary),
            children: DomVec::from_const_slice(&[]),
            css: azul_css::css::CssVec::from_const_slice(&[]),
            estimated_total_children: 0,
        }
    }

    /// Creates an empty `<summary>` element (used as the first child heading of `<details>`) with accessibility metadata `aria`.
    ///
    /// # Arguments
    ///
    /// * `aria` - Aria parameter (`SmallAriaInfo`, passed as `SmallAriaInfo`).
    ///
    /// # Returns
    ///
    /// A new `Dom` instance initialized via `create_summary` (for example `Dom::create_summary(...)`).
    #[inline]
    #[allow(clippy::needless_pass_by_value)] // owned azul C-ABI value taken by value (FFI ownership-transfer convention)
    #[must_use]
    pub fn create_summary(aria: SmallAriaInfo) -> Self {
        Self::create_summary_no_a11y().with_accessibility_info(aria.to_full_info())
    }

    /// Creates a summary element with text without accessibility information.
    ///
    /// Prefer `create_summary_with_text` so that screen readers announce the disclosure heading.
    ///
    /// # Arguments
    ///
    /// * `text` - Text content string (for example `"Hello, world!"`).
    ///
    /// # Returns
    ///
    /// A new `Dom` instance initialized via `create_summary_with_text_no_a11y` (for example `Dom::create_summary_with_text_no_a11y(...)`).
    #[inline]
    pub fn create_summary_with_text_no_a11y<S: Into<AzString>>(text: S) -> Self {
        Self::create_summary_no_a11y().with_child(
            Self::create_text_do_not_use_without_block_level_wrapper(text),
        )
    }

    /// Creates a `<summary>` element with `text` and accessibility metadata `aria`.
    ///
    /// # Arguments
    ///
    /// * `text` - Text content string (for example `"Hello, world!"`).
    /// * `aria` - Aria parameter (`SmallAriaInfo`, passed as `SmallAriaInfo`).
    ///
    /// # Returns
    ///
    /// A new `Dom` instance initialized via `create_summary_with_text` (for example `Dom::create_summary_with_text(...)`).
    #[inline]
    #[allow(clippy::needless_pass_by_value)] // owned azul C-ABI value taken by value (FFI
                                             // ownership-transfer convention)
    pub fn create_summary_with_text<S: Into<AzString>>(text: S, aria: SmallAriaInfo) -> Self {
        Self::create_summary_with_text_no_a11y(text).with_accessibility_info(aria.to_full_info())
    }

    /// Creates a dialog element without accessibility information.
    ///
    /// Prefer `Dom::create_dialog` so that the dialog's purpose, modality,
    /// and described-by relationship are surfaced to assistive technologies.
    ///
    /// # Returns
    ///
    /// A new `Dom` instance initialized via `create_dialog_no_a11y` (for example `Dom::create_dialog_no_a11y(...)`).
    #[inline]
    #[must_use]
    pub const fn create_dialog_no_a11y() -> Self {
        Self {
            root: NodeData::create_node(NodeType::Dialog),
            children: DomVec::from_const_slice(&[]),
            css: azul_css::css::CssVec::from_const_slice(&[]),
            estimated_total_children: 0,
        }
    }

    /// Creates a `<dialog>` element with accessibility metadata `aria`.
    ///
    /// # Arguments
    ///
    /// * `aria` - Aria parameter (`DialogAriaInfo`, passed as `DialogAriaInfo`).
    ///
    /// # Returns
    ///
    /// A new `Dom` instance initialized via `create_dialog` (for example `Dom::create_dialog(...)`).
    #[inline]
    #[allow(clippy::needless_pass_by_value)] // owned azul C-ABI value taken by value (FFI ownership-transfer convention)
    #[must_use]
    pub fn create_dialog(aria: DialogAriaInfo) -> Self {
        Self::create_dialog_no_a11y().with_accessibility_info(aria.to_full_info())
    }

    // Basic Structural Elements

    /// Creates an inline `<br>` line-break DOM element.
    ///
    /// # Returns
    ///
    /// A new `Dom` instance initialized via `create_br` (for example `Dom::create_br(...)`).
    #[inline]
    #[must_use]
    pub const fn create_br() -> Self {
        Self {
            root: NodeData::create_node(NodeType::Br),
            children: DomVec::from_const_slice(&[]),
            css: azul_css::css::CssVec::from_const_slice(&[]),
            estimated_total_children: 0,
        }
    }
    /// Creates a raw text leaf node for use inside a block-level container (`div`, `p`, `h1`, ...).
    /// Bare text nodes have no layout box and ignore styles, callbacks, `tab_index`, and `dataset`; prefer `create_*_with_text` constructors.
    ///
    /// # Arguments
    ///
    /// * `value` - Value string (for example `"Hello"`).
    ///
    /// # Returns
    ///
    /// A new `Dom` instance initialized via `create_text_do_not_use_without_block_level_wrapper` (for example `Dom::create_text_do_not_use_without_block_level_wrapper(...)`).
    #[inline]
    pub fn create_text_do_not_use_without_block_level_wrapper<S: Into<AzString>>(value: S) -> Self {
        Self::create_node(NodeType::Text(BoxOrStatic::heap(
            azul_css::input_chars::normalize_input_az_string(value.into()),
        )))
    }
    /// Creates an `<img>` / replaced image DOM element backed by `image`.
    ///
    /// # Arguments
    ///
    /// * `image` - Encoded or decoded `ImageRef` asset handle (for example `ImageRef::decode_png(...)`).
    ///
    /// # Returns
    ///
    /// A new `Dom` instance initialized via `create_image` (for example `Dom::create_image(...)`).
    #[inline]
    #[must_use]
    pub fn create_image(image: ImageRef) -> Self {
        Self::create_node(NodeType::Image(BoxOrStatic::heap(image)))
    }
    /// Creates an `<icon>` node resolved during styling by the active icon provider.
    ///
    /// # Arguments
    ///
    /// * `icon_name` - Symbolic icon identifier resolved by the active `IconProvider` (for example `"folder-open"`).
    ///
    /// # Returns
    ///
    /// A new `Dom` instance initialized via `create_icon` (for example `Dom::create_icon(...)`).
    #[inline]
    pub fn create_icon<S: Into<AzString>>(icon_name: S) -> Self {
        // The empty text leaf is where icon resolution writes a font icon's
        // glyph (the node itself becomes the inline `<span>` box around it):
        // the arena is DFS-ordered, so the leaf has to exist from the start -
        // see `icon::resolve_icons_in_styled_dom`. `<icon>name</icon>` in
        // markup has its spec text in that place.
        Self::create_node(NodeType::Icon(BoxOrStatic::heap(icon_name.into())))
            .with_child(Self::create_text_do_not_use_without_block_level_wrapper(""))
    }

    /// Creates a `VirtualView`-backed icon that can be swapped at runtime via `CallbackInfo::set_icon` without rebuilding the parent layout.
    /// Sizes like a replaced element (`auto` uses the icon's natural dimensions).
    ///
    /// # Arguments
    ///
    /// * `icon_name` - Symbolic icon identifier resolved by the active `IconProvider` (for example `"folder-open"`).
    ///
    /// # Returns
    ///
    /// A new `Dom` instance initialized via `create_icon_view` (for example `Dom::create_icon_view(...)`).
    #[inline]
    #[must_use]
    #[cfg(feature = "css_parser")]
    pub fn create_icon_view<S: Into<AzString>>(icon_name: S) -> Self {
        crate::icon::icon_view(icon_name, AzString::from_const_str(""))
    }

    /// `create_icon_view` whose icon is styled with `css` (a
    /// declaration list, as `with_css` takes it), on the icon inside the
    /// view: a swappable icon drawn at the size its page asks for.
    ///
    /// # Arguments
    ///
    /// * `icon_name` - Symbolic icon identifier resolved by the active `IconProvider` (for example `"folder-open"`).
    /// * `css` - Css string (for example `"Hello"`).
    ///
    /// # Returns
    ///
    /// A new `Dom` instance initialized via `create_icon_view_with_css` (for example `Dom::create_icon_view_with_css(...)`).
    #[inline]
    #[must_use]
    #[cfg(feature = "css_parser")]
    pub fn create_icon_view_with_css<S: Into<AzString>, C: Into<AzString>>(
        icon_name: S,
        css: C,
    ) -> Self {
        crate::icon::icon_view(icon_name, css)
    }

    /// Creates a scrollable virtualized container node populated dynamically by `callback` with state `data`.
    ///
    /// # Arguments
    ///
    /// * `data` - Caller-owned user state passed through to the callback via `RefAny` (for example `RefAny::new(MyState::default())`).
    /// * `callback` - Callback of type `VirtualViewCallback` invoked by `Dom::create_virtual_view` (`VirtualViewCallback` callback wrapper).
    ///
    /// # Returns
    ///
    /// A new `Dom` instance initialized via `create_virtual_view` (for example `Dom::create_virtual_view(...)`).
    #[inline]
    pub fn create_virtual_view(data: RefAny, callback: impl Into<VirtualViewCallback>) -> Self {
        Self::create_from_data(NodeData::create_virtual_view(data, callback))
    }

    /// Creates an invisible probe node that starts platform geolocation updates while present in the active DOM.
    ///
    /// # Arguments
    ///
    /// * `config` - Config parameter (`GeolocationProbeConfig`, passed as `GeolocationProbeConfig`).
    ///
    /// # Returns
    ///
    /// A new `Dom` instance initialized via `create_geolocation_probe` (for example `Dom::create_geolocation_probe(...)`).
    #[inline]
    #[must_use]
    pub fn create_geolocation_probe(config: crate::geolocation::GeolocationProbeConfig) -> Self {
        Self::create_node(NodeType::GeolocationProbe(config))
    }

    /// Creates a `<webview>` element displaying `src` (defaults to 300x150 unless sized via CSS or attributes).
    /// Emits navigation, load, and title events readable via `CallbackInfo::get_webview_event`; updating `src` or calling `CallbackInfo::webview_navigate` navigates the view.
    ///
    /// # Arguments
    ///
    /// * `src` - Src string (for example `"Hello"`).
    ///
    /// # Returns
    ///
    /// A new `Dom` instance initialized via `create_webview` (for example `Dom::create_webview(...)`).
    #[inline]
    #[must_use]
    pub fn create_webview(src: AzString) -> Self {
        Self::create_from_data(NodeData::create_webview(src))
    }

    /// `create_webview` with an explicit configuration, e.g. the
    /// app's persistent store (`WebViewConfig::persistent()`).
    ///
    /// # Arguments
    ///
    /// * `src` - Src string (for example `"Hello"`).
    /// * `config` - Config parameter (`WebViewConfig`, passed as `WebViewConfig`).
    ///
    /// # Returns
    ///
    /// A new `Dom` instance initialized via `create_webview_with_config` (for example `Dom::create_webview_with_config(...)`).
    #[inline]
    #[must_use]
    pub fn create_webview_with_config(
        src: AzString,
        config: crate::webview::WebViewConfig,
    ) -> Self {
        Self::create_from_data(NodeData::create_webview_with_config(src, config))
    }

    // Semantic HTML Elements with Accessibility Guidance

    /// Creates an empty `<p>` paragraph element.
    ///
    /// # Returns
    ///
    /// A new `Dom` instance initialized via `create_p` (for example `Dom::create_p(...)`).
    #[inline]
    #[must_use]
    pub const fn create_p() -> Self {
        Self {
            root: NodeData::create_node(NodeType::P),
            children: DomVec::from_const_slice(&[]),
            css: azul_css::css::CssVec::from_const_slice(&[]),
            estimated_total_children: 0,
        }
    }

    /// Creates an empty `<h1>` top-level heading element.
    ///
    /// # Returns
    ///
    /// A new `Dom` instance initialized via `create_h1` (for example `Dom::create_h1(...)`).
    #[inline]
    #[must_use]
    pub const fn create_h1() -> Self {
        Self {
            root: NodeData::create_node(NodeType::H1),
            children: DomVec::from_const_slice(&[]),
            css: azul_css::css::CssVec::from_const_slice(&[]),
            estimated_total_children: 0,
        }
    }

    /// Creates an `<h1>` top-level heading element containing `text`.
    ///
    /// # Arguments
    ///
    /// * `text` - Text content string (for example `"Hello, world!"`).
    ///
    /// # Returns
    ///
    /// A new `Dom` instance initialized via `create_h1_with_text` (for example `Dom::create_h1_with_text(...)`).
    #[inline]
    pub fn create_h1_with_text<S: Into<AzString>>(text: S) -> Self {
        Self::create_h1().with_child(Self::create_text_do_not_use_without_block_level_wrapper(
            text,
        ))
    }

    /// Creates an empty `<h2>` section heading element.
    ///
    /// # Returns
    ///
    /// A new `Dom` instance initialized via `create_h2` (for example `Dom::create_h2(...)`).
    #[inline]
    #[must_use]
    pub const fn create_h2() -> Self {
        Self {
            root: NodeData::create_node(NodeType::H2),
            children: DomVec::from_const_slice(&[]),
            css: azul_css::css::CssVec::from_const_slice(&[]),
            estimated_total_children: 0,
        }
    }

    /// Creates an `<h2>` section heading element containing `text`.
    ///
    /// # Arguments
    ///
    /// * `text` - Text content string (for example `"Hello, world!"`).
    ///
    /// # Returns
    ///
    /// A new `Dom` instance initialized via `create_h2_with_text` (for example `Dom::create_h2_with_text(...)`).
    #[inline]
    pub fn create_h2_with_text<S: Into<AzString>>(text: S) -> Self {
        Self::create_h2().with_child(Self::create_text_do_not_use_without_block_level_wrapper(
            text,
        ))
    }

    /// Creates an empty `<h3>` subsection heading element.
    ///
    /// # Returns
    ///
    /// A new `Dom` instance initialized via `create_h3` (for example `Dom::create_h3(...)`).
    #[inline]
    #[must_use]
    pub const fn create_h3() -> Self {
        Self {
            root: NodeData::create_node(NodeType::H3),
            children: DomVec::from_const_slice(&[]),
            css: azul_css::css::CssVec::from_const_slice(&[]),
            estimated_total_children: 0,
        }
    }

    /// Creates an `<h3>` heading element containing `text`.
    ///
    /// # Arguments
    ///
    /// * `text` - Text content string (for example `"Hello, world!"`).
    ///
    /// # Returns
    ///
    /// A new `Dom` instance initialized via `create_h3_with_text` (for example `Dom::create_h3_with_text(...)`).
    #[inline]
    pub fn create_h3_with_text<S: Into<AzString>>(text: S) -> Self {
        Self::create_h3().with_child(Self::create_text_do_not_use_without_block_level_wrapper(
            text,
        ))
    }

    /// Creates an empty heading level 4 element.
    ///
    /// # Returns
    ///
    /// A new `Dom` instance initialized via `create_h4` (for example `Dom::create_h4(...)`).
    #[inline]
    #[must_use]
    pub const fn create_h4() -> Self {
        Self {
            root: NodeData::create_node(NodeType::H4),
            children: DomVec::from_const_slice(&[]),
            css: azul_css::css::CssVec::from_const_slice(&[]),
            estimated_total_children: 0,
        }
    }

    /// Creates an `<h4>` heading element containing `text`.
    ///
    /// # Arguments
    ///
    /// * `text` - Text content string (for example `"Hello, world!"`).
    ///
    /// # Returns
    ///
    /// A new `Dom` instance initialized via `create_h4_with_text` (for example `Dom::create_h4_with_text(...)`).
    #[inline]
    pub fn create_h4_with_text<S: Into<AzString>>(text: S) -> Self {
        Self::create_h4().with_child(Self::create_text_do_not_use_without_block_level_wrapper(
            text,
        ))
    }

    /// Creates an empty heading level 5 element.
    ///
    /// # Returns
    ///
    /// A new `Dom` instance initialized via `create_h5` (for example `Dom::create_h5(...)`).
    #[inline]
    #[must_use]
    pub const fn create_h5() -> Self {
        Self {
            root: NodeData::create_node(NodeType::H5),
            children: DomVec::from_const_slice(&[]),
            css: azul_css::css::CssVec::from_const_slice(&[]),
            estimated_total_children: 0,
        }
    }

    /// Creates an `<h5>` heading element containing `text`.
    ///
    /// # Arguments
    ///
    /// * `text` - Text content string (for example `"Hello, world!"`).
    ///
    /// # Returns
    ///
    /// A new `Dom` instance initialized via `create_h5_with_text` (for example `Dom::create_h5_with_text(...)`).
    #[inline]
    pub fn create_h5_with_text<S: Into<AzString>>(text: S) -> Self {
        Self::create_h5().with_child(Self::create_text_do_not_use_without_block_level_wrapper(
            text,
        ))
    }

    /// Creates an empty heading level 6 element.
    ///
    /// # Returns
    ///
    /// A new `Dom` instance initialized via `create_h6` (for example `Dom::create_h6(...)`).
    #[inline]
    #[must_use]
    pub const fn create_h6() -> Self {
        Self {
            root: NodeData::create_node(NodeType::H6),
            children: DomVec::from_const_slice(&[]),
            css: azul_css::css::CssVec::from_const_slice(&[]),
            estimated_total_children: 0,
        }
    }

    /// Creates an `<h6>` heading element containing `text`.
    ///
    /// # Arguments
    ///
    /// * `text` - Text content string (for example `"Hello, world!"`).
    ///
    /// # Returns
    ///
    /// A new `Dom` instance initialized via `create_h6_with_text` (for example `Dom::create_h6_with_text(...)`).
    #[inline]
    pub fn create_h6_with_text<S: Into<AzString>>(text: S) -> Self {
        Self::create_h6().with_child(Self::create_text_do_not_use_without_block_level_wrapper(
            text,
        ))
    }

    /// Creates an empty `<span>` inline container element.
    ///
    /// # Returns
    ///
    /// A new `Dom` instance initialized via `create_span` (for example `Dom::create_span(...)`).
    #[inline]
    #[must_use]
    pub const fn create_span() -> Self {
        Self {
            root: NodeData::create_node(NodeType::Span),
            children: DomVec::from_const_slice(&[]),
            css: azul_css::css::CssVec::from_const_slice(&[]),
            estimated_total_children: 0,
        }
    }

    /// Creates a `<span>` inline container containing `text`.
    ///
    /// # Arguments
    ///
    /// * `text` - Text content string (for example `"Hello, world!"`).
    ///
    /// # Returns
    ///
    /// A new `Dom` instance initialized via `create_span_with_text` (for example `Dom::create_span_with_text(...)`).
    #[inline]
    pub fn create_span_with_text<S: Into<AzString>>(text: S) -> Self {
        Self::create_span().with_child(Self::create_text_do_not_use_without_block_level_wrapper(
            text,
        ))
    }

    /// Creates an empty `<strong>` strong-importance element.
    ///
    /// # Returns
    ///
    /// A new `Dom` instance initialized via `create_strong` (for example `Dom::create_strong(...)`).
    #[inline]
    #[must_use]
    pub const fn create_strong() -> Self {
        Self {
            root: NodeData::create_node(NodeType::Strong),
            children: DomVec::from_const_slice(&[]),
            css: azul_css::css::CssVec::from_const_slice(&[]),
            estimated_total_children: 0,
        }
    }

    /// Creates a `<strong>` strong-importance element containing `text`.
    ///
    /// # Arguments
    ///
    /// * `text` - Text content string (for example `"Hello, world!"`).
    ///
    /// # Returns
    ///
    /// A new `Dom` instance initialized via `create_strong_with_text` (for example `Dom::create_strong_with_text(...)`).
    #[inline]
    pub fn create_strong_with_text<S: Into<AzString>>(text: S) -> Self {
        Self::create_strong().with_child(Self::create_text_do_not_use_without_block_level_wrapper(
            text,
        ))
    }

    /// Creates an empty `<em>` stress-emphasis element.
    ///
    /// # Returns
    ///
    /// A new `Dom` instance initialized via `create_em` (for example `Dom::create_em(...)`).
    #[inline]
    #[must_use]
    pub const fn create_em() -> Self {
        Self {
            root: NodeData::create_node(NodeType::Em),
            children: DomVec::from_const_slice(&[]),
            css: azul_css::css::CssVec::from_const_slice(&[]),
            estimated_total_children: 0,
        }
    }

    /// Creates an `<em>` stress-emphasis element containing `text`.
    ///
    /// # Arguments
    ///
    /// * `text` - Text content string (for example `"Hello, world!"`).
    ///
    /// # Returns
    ///
    /// A new `Dom` instance initialized via `create_em_with_text` (for example `Dom::create_em_with_text(...)`).
    #[inline]
    pub fn create_em_with_text<S: Into<AzString>>(text: S) -> Self {
        Self::create_em().with_child(Self::create_text_do_not_use_without_block_level_wrapper(
            text,
        ))
    }

    /// Creates an empty `<code>` inline code element.
    ///
    /// # Returns
    ///
    /// A new `Dom` instance initialized via `create_code` (for example `Dom::create_code(...)`).
    #[inline]
    #[must_use]
    pub fn create_code() -> Self {
        Self::create_node(NodeType::Code)
    }

    /// Creates a `<code>` inline code element containing `code`.
    ///
    /// # Arguments
    ///
    /// * `code` - Code string (for example `"Hello"`).
    ///
    /// # Returns
    ///
    /// A new `Dom` instance initialized via `create_code_with_text` (for example `Dom::create_code_with_text(...)`).
    #[inline]
    pub fn create_code_with_text<S: Into<AzString>>(code: S) -> Self {
        Self::create_code().with_child(Self::create_text_do_not_use_without_block_level_wrapper(
            code,
        ))
    }

    /// Creates an empty `<pre>` preformatted text element.
    ///
    /// # Returns
    ///
    /// A new `Dom` instance initialized via `create_pre` (for example `Dom::create_pre(...)`).
    #[inline]
    #[must_use]
    pub fn create_pre() -> Self {
        Self::create_node(NodeType::Pre)
    }

    /// Creates a `<pre>` preformatted text element preserving whitespace and line breaks.
    ///
    /// # Arguments
    ///
    /// * `text` - Text content string (for example `"Hello, world!"`).
    ///
    /// # Returns
    ///
    /// A new `Dom` instance initialized via `create_pre_with_text` (for example `Dom::create_pre_with_text(...)`).
    #[inline]
    pub fn create_pre_with_text<S: Into<AzString>>(text: S) -> Self {
        Self::create_pre().with_child(Self::create_text_do_not_use_without_block_level_wrapper(
            text,
        ))
    }

    /// Creates an empty `<blockquote>` quotation element.
    ///
    /// # Returns
    ///
    /// A new `Dom` instance initialized via `create_blockquote` (for example `Dom::create_blockquote(...)`).
    #[inline]
    #[must_use]
    pub fn create_blockquote() -> Self {
        Self::create_node(NodeType::BlockQuote)
    }

    /// Creates a `<blockquote>` quotation element containing `text`.
    ///
    /// # Arguments
    ///
    /// * `text` - Text content string (for example `"Hello, world!"`).
    ///
    /// # Returns
    ///
    /// A new `Dom` instance initialized via `create_blockquote_with_text` (for example `Dom::create_blockquote_with_text(...)`).
    #[inline]
    pub fn create_blockquote_with_text<S: Into<AzString>>(text: S) -> Self {
        Self::create_blockquote().with_child(
            Self::create_text_do_not_use_without_block_level_wrapper(text),
        )
    }

    /// Creates an empty `<cite>` citation element.
    ///
    /// # Returns
    ///
    /// A new `Dom` instance initialized via `create_cite` (for example `Dom::create_cite(...)`).
    #[inline]
    #[must_use]
    pub fn create_cite() -> Self {
        Self::create_node(NodeType::Cite)
    }

    /// Creates a `<cite>` citation element containing `text`.
    ///
    /// # Arguments
    ///
    /// * `text` - Text content string (for example `"Hello, world!"`).
    ///
    /// # Returns
    ///
    /// A new `Dom` instance initialized via `create_cite_with_text` (for example `Dom::create_cite_with_text(...)`).
    #[inline]
    pub fn create_cite_with_text<S: Into<AzString>>(text: S) -> Self {
        Self::create_cite().with_child(Self::create_text_do_not_use_without_block_level_wrapper(
            text,
        ))
    }

    /// Creates an empty `<abbr>` abbreviation element.
    ///
    /// # Returns
    ///
    /// A new `Dom` instance initialized via `create_abbr` (for example `Dom::create_abbr(...)`).
    #[inline]
    #[must_use]
    pub fn create_abbr() -> Self {
        Self::create_node(NodeType::Abbr)
    }

    /// Creates an `<abbr>` element displaying `abbr_text` with full expansion in its `title` attribute.
    ///
    /// # Arguments
    ///
    /// * `abbr_text` - Abbr text string (for example `"Hello"`).
    /// * `title` - Human-readable title string (for example `"Preferences"`).
    ///
    /// # Returns
    ///
    /// A new `Dom` instance initialized via `create_abbr_with_title` (for example `Dom::create_abbr_with_title(...)`).
    #[inline]
    #[must_use]
    pub fn create_abbr_with_title(abbr_text: AzString, title: AzString) -> Self {
        Self::create_node(NodeType::Abbr)
            .with_attribute(AttributeType::Title(title))
            .with_child(Self::create_text_do_not_use_without_block_level_wrapper(
                abbr_text,
            ))
    }

    /// Creates an empty `<kbd>` keyboard-input element.
    ///
    /// # Returns
    ///
    /// A new `Dom` instance initialized via `create_kbd` (for example `Dom::create_kbd(...)`).
    #[inline]
    #[must_use]
    pub fn create_kbd() -> Self {
        Self::create_node(NodeType::Kbd)
    }

    /// Creates a `<kbd>` keyboard-input element containing `text`.
    ///
    /// # Arguments
    ///
    /// * `text` - Text content string (for example `"Hello, world!"`).
    ///
    /// # Returns
    ///
    /// A new `Dom` instance initialized via `create_kbd_with_text` (for example `Dom::create_kbd_with_text(...)`).
    #[inline]
    pub fn create_kbd_with_text<S: Into<AzString>>(text: S) -> Self {
        Self::create_kbd().with_child(Self::create_text_do_not_use_without_block_level_wrapper(
            text,
        ))
    }

    /// Creates an empty `<samp>` sample-output element.
    ///
    /// # Returns
    ///
    /// A new `Dom` instance initialized via `create_samp` (for example `Dom::create_samp(...)`).
    #[inline]
    #[must_use]
    pub fn create_samp() -> Self {
        Self::create_node(NodeType::Samp)
    }

    /// Creates a `<samp>` sample-output element containing `text`.
    ///
    /// # Arguments
    ///
    /// * `text` - Text content string (for example `"Hello, world!"`).
    ///
    /// # Returns
    ///
    /// A new `Dom` instance initialized via `create_samp_with_text` (for example `Dom::create_samp_with_text(...)`).
    #[inline]
    pub fn create_samp_with_text<S: Into<AzString>>(text: S) -> Self {
        Self::create_samp().with_child(Self::create_text_do_not_use_without_block_level_wrapper(
            text,
        ))
    }

    /// Creates an empty `<var>` variable element.
    ///
    /// # Returns
    ///
    /// A new `Dom` instance initialized via `create_var` (for example `Dom::create_var(...)`).
    #[inline]
    #[must_use]
    pub fn create_var() -> Self {
        Self::create_node(NodeType::Var)
    }

    /// Creates a `<var>` variable element containing `text`.
    ///
    /// # Arguments
    ///
    /// * `text` - Text content string (for example `"Hello, world!"`).
    ///
    /// # Returns
    ///
    /// A new `Dom` instance initialized via `create_var_with_text` (for example `Dom::create_var_with_text(...)`).
    #[inline]
    pub fn create_var_with_text<S: Into<AzString>>(text: S) -> Self {
        Self::create_var().with_child(Self::create_text_do_not_use_without_block_level_wrapper(
            text,
        ))
    }

    /// Creates an empty subscript element.
    ///
    /// # Returns
    ///
    /// A new `Dom` instance initialized via `create_sub` (for example `Dom::create_sub(...)`).
    #[inline]
    #[must_use]
    pub fn create_sub() -> Self {
        Self::create_node(NodeType::Sub)
    }

    /// Creates a `<sub>` subscript element containing `text`.
    ///
    /// # Arguments
    ///
    /// * `text` - Text content string (for example `"Hello, world!"`).
    ///
    /// # Returns
    ///
    /// A new `Dom` instance initialized via `create_sub_with_text` (for example `Dom::create_sub_with_text(...)`).
    #[inline]
    pub fn create_sub_with_text<S: Into<AzString>>(text: S) -> Self {
        Self::create_sub().with_child(Self::create_text_do_not_use_without_block_level_wrapper(
            text,
        ))
    }

    /// Creates an empty superscript element.
    ///
    /// # Returns
    ///
    /// A new `Dom` instance initialized via `create_sup` (for example `Dom::create_sup(...)`).
    #[inline]
    #[must_use]
    pub fn create_sup() -> Self {
        Self::create_node(NodeType::Sup)
    }

    /// Creates a `<sup>` superscript element containing `text`.
    ///
    /// # Arguments
    ///
    /// * `text` - Text content string (for example `"Hello, world!"`).
    ///
    /// # Returns
    ///
    /// A new `Dom` instance initialized via `create_sup_with_text` (for example `Dom::create_sup_with_text(...)`).
    #[inline]
    pub fn create_sup_with_text<S: Into<AzString>>(text: S) -> Self {
        Self::create_sup().with_child(Self::create_text_do_not_use_without_block_level_wrapper(
            text,
        ))
    }

    /// Creates an empty underline element.
    ///
    /// # Returns
    ///
    /// A new `Dom` instance initialized via `create_u` (for example `Dom::create_u(...)`).
    #[inline]
    #[must_use]
    pub fn create_u() -> Self {
        Self::create_node(NodeType::U)
    }

    /// Creates a `<u>` underlined text element containing `text`.
    ///
    /// # Arguments
    ///
    /// * `text` - Text content string (for example `"Hello, world!"`).
    ///
    /// # Returns
    ///
    /// A new `Dom` instance initialized via `create_u_with_text` (for example `Dom::create_u_with_text(...)`).
    #[inline]
    pub fn create_u_with_text<S: Into<AzString>>(text: S) -> Self {
        Self::create_u().with_child(Self::create_text_do_not_use_without_block_level_wrapper(
            text,
        ))
    }

    /// Creates an empty strikethrough element.
    ///
    /// # Returns
    ///
    /// A new `Dom` instance initialized via `create_s` (for example `Dom::create_s(...)`).
    #[inline]
    #[must_use]
    pub fn create_s() -> Self {
        Self::create_node(NodeType::S)
    }

    /// Creates an `<s>` strikethrough text element containing `text`.
    ///
    /// # Arguments
    ///
    /// * `text` - Text content string (for example `"Hello, world!"`).
    ///
    /// # Returns
    ///
    /// A new `Dom` instance initialized via `create_s_with_text` (for example `Dom::create_s_with_text(...)`).
    #[inline]
    pub fn create_s_with_text<S: Into<AzString>>(text: S) -> Self {
        Self::create_s().with_child(Self::create_text_do_not_use_without_block_level_wrapper(
            text,
        ))
    }

    /// Creates an empty mark element.
    ///
    /// # Returns
    ///
    /// A new `Dom` instance initialized via `create_mark` (for example `Dom::create_mark(...)`).
    #[inline]
    #[must_use]
    pub fn create_mark() -> Self {
        Self::create_node(NodeType::Mark)
    }

    /// Creates a `<mark>` highlighted text element containing `text`.
    ///
    /// # Arguments
    ///
    /// * `text` - Text content string (for example `"Hello, world!"`).
    ///
    /// # Returns
    ///
    /// A new `Dom` instance initialized via `create_mark_with_text` (for example `Dom::create_mark_with_text(...)`).
    #[inline]
    pub fn create_mark_with_text<S: Into<AzString>>(text: S) -> Self {
        Self::create_mark().with_child(Self::create_text_do_not_use_without_block_level_wrapper(
            text,
        ))
    }

    /// Creates an empty deleted text element.
    ///
    /// # Returns
    ///
    /// A new `Dom` instance initialized via `create_del` (for example `Dom::create_del(...)`).
    #[inline]
    #[must_use]
    pub fn create_del() -> Self {
        Self::create_node(NodeType::Del)
    }

    /// Creates a `<del>` deleted text element containing `text`.
    ///
    /// # Arguments
    ///
    /// * `text` - Text content string (for example `"Hello, world!"`).
    ///
    /// # Returns
    ///
    /// A new `Dom` instance initialized via `create_del_with_text` (for example `Dom::create_del_with_text(...)`).
    #[inline]
    pub fn create_del_with_text<S: Into<AzString>>(text: S) -> Self {
        Self::create_del().with_child(Self::create_text_do_not_use_without_block_level_wrapper(
            text,
        ))
    }

    /// Creates an empty inserted text element.
    ///
    /// # Returns
    ///
    /// A new `Dom` instance initialized via `create_ins` (for example `Dom::create_ins(...)`).
    #[inline]
    #[must_use]
    pub fn create_ins() -> Self {
        Self::create_node(NodeType::Ins)
    }

    /// Creates an `<ins>` inserted-text element containing `text`.
    ///
    /// # Arguments
    ///
    /// * `text` - Text content string (for example `"Hello, world!"`).
    ///
    /// # Returns
    ///
    /// A new `Dom` instance initialized via `create_ins_with_text` (for example `Dom::create_ins_with_text(...)`).
    #[inline]
    pub fn create_ins_with_text<S: Into<AzString>>(text: S) -> Self {
        Self::create_ins().with_child(Self::create_text_do_not_use_without_block_level_wrapper(
            text,
        ))
    }

    /// Creates an empty definition element.
    ///
    /// # Returns
    ///
    /// A new `Dom` instance initialized via `create_dfn` (for example `Dom::create_dfn(...)`).
    #[inline]
    #[must_use]
    pub fn create_dfn() -> Self {
        Self::create_node(NodeType::Dfn)
    }

    /// Creates a `<dfn>` term-definition element containing `text`.
    ///
    /// # Arguments
    ///
    /// * `text` - Text content string (for example `"Hello, world!"`).
    ///
    /// # Returns
    ///
    /// A new `Dom` instance initialized via `create_dfn_with_text` (for example `Dom::create_dfn_with_text(...)`).
    #[inline]
    pub fn create_dfn_with_text<S: Into<AzString>>(text: S) -> Self {
        Self::create_dfn().with_child(Self::create_text_do_not_use_without_block_level_wrapper(
            text,
        ))
    }

    /// Creates a `<time>` element displaying `text` with optional machine-readable `datetime`.
    ///
    /// # Arguments
    ///
    /// * `text` - Text content string (for example `"Hello, world!"`).
    /// * `datetime` - Optional `OptionString` specifying datetime (pass `None` to use the default or omit).
    ///
    /// # Returns
    ///
    /// A new `Dom` instance initialized via `create_time` (for example `Dom::create_time(...)`).
    #[inline]
    #[must_use]
    pub fn create_time(text: AzString, datetime: OptionString) -> Self {
        let mut element = Self::create_node(NodeType::Time).with_child(
            Self::create_text_do_not_use_without_block_level_wrapper(text),
        );
        if let OptionString::Some(dt) = datetime {
            element = element.with_attribute(AttributeType::Custom(AttributeNameValue {
                attr_name: "datetime".into(),
                value: dt,
            }));
        }
        element
    }

    /// Creates an empty `<bdo>` bidirectional override element (pair with `dir` attribute).
    ///
    /// # Returns
    ///
    /// A new `Dom` instance initialized via `create_bdo` (for example `Dom::create_bdo(...)`).
    #[inline]
    #[must_use]
    pub fn create_bdo() -> Self {
        Self::create_node(NodeType::Bdo)
    }

    /// Creates a `<bdo>` bidirectional override element containing `text` (pair with `dir` attribute).
    ///
    /// # Arguments
    ///
    /// * `text` - Text content string (for example `"Hello, world!"`).
    ///
    /// # Returns
    ///
    /// A new `Dom` instance initialized via `create_bdo_with_text` (for example `Dom::create_bdo_with_text(...)`).
    #[inline]
    pub fn create_bdo_with_text<S: Into<AzString>>(text: S) -> Self {
        Self::create_bdo().with_child(Self::create_text_do_not_use_without_block_level_wrapper(
            text,
        ))
    }

    // Additional inline / text-level elements

    /// Creates an empty `<b>` bold text element (prefer `create_strong` for semantic importance).
    ///
    /// # Returns
    ///
    /// A new `Dom` instance initialized via `create_b` (for example `Dom::create_b(...)`).
    #[inline]
    #[must_use]
    pub fn create_b() -> Self {
        Self::create_node(NodeType::B)
    }

    /// Creates a `<b>` bold text element containing `text` (prefer `create_strong_with_text` for semantic importance).
    ///
    /// # Arguments
    ///
    /// * `text` - Text content string (for example `"Hello, world!"`).
    ///
    /// # Returns
    ///
    /// A new `Dom` instance initialized via `create_b_with_text` (for example `Dom::create_b_with_text(...)`).
    #[inline]
    pub fn create_b_with_text<S: Into<AzString>>(text: S) -> Self {
        Self::create_b().with_child(Self::create_text_do_not_use_without_block_level_wrapper(
            text,
        ))
    }

    /// Creates an empty `<i>` italic element (prefer `create_em` for stress emphasis).
    ///
    /// # Returns
    ///
    /// A new `Dom` instance initialized via `create_i` (for example `Dom::create_i(...)`).
    #[inline]
    #[must_use]
    pub fn create_i() -> Self {
        Self::create_node(NodeType::I)
    }

    /// Creates an `<i>` italic text element containing `text` (prefer `create_em_with_text` for stress emphasis).
    ///
    /// # Arguments
    ///
    /// * `text` - Text content string (for example `"Hello, world!"`).
    ///
    /// # Returns
    ///
    /// A new `Dom` instance initialized via `create_i_with_text` (for example `Dom::create_i_with_text(...)`).
    #[inline]
    pub fn create_i_with_text<S: Into<AzString>>(text: S) -> Self {
        Self::create_i().with_child(Self::create_text_do_not_use_without_block_level_wrapper(
            text,
        ))
    }

    /// Creates an empty `<small>` fine-print element.
    ///
    /// # Returns
    ///
    /// A new `Dom` instance initialized via `create_small` (for example `Dom::create_small(...)`).
    #[inline]
    #[must_use]
    pub fn create_small() -> Self {
        Self::create_node(NodeType::Small)
    }

    /// Creates a `<small>` fine-print element containing `text`.
    ///
    /// # Arguments
    ///
    /// * `text` - Text content string (for example `"Hello, world!"`).
    ///
    /// # Returns
    ///
    /// A new `Dom` instance initialized via `create_small_with_text` (for example `Dom::create_small_with_text(...)`).
    #[inline]
    pub fn create_small_with_text<S: Into<AzString>>(text: S) -> Self {
        Self::create_small().with_child(Self::create_text_do_not_use_without_block_level_wrapper(
            text,
        ))
    }

    /// Creates an empty `<big>` element.
    ///
    /// **Note**: Deprecated in HTML5. Prefer CSS `font-size`.
    ///
    /// # Returns
    ///
    /// A new `Dom` instance initialized via `create_big` (for example `Dom::create_big(...)`).
    #[inline]
    #[must_use]
    pub fn create_big() -> Self {
        Self::create_node(NodeType::Big)
    }

    /// Creates a `<big>` element with text.
    ///
    /// **Note**: Deprecated in HTML5. Prefer CSS `font-size`.
    ///
    /// # Arguments
    ///
    /// * `text` - Text content string (for example `"Hello, world!"`).
    ///
    /// # Returns
    ///
    /// A new `Dom` instance initialized via `create_big_with_text` (for example `Dom::create_big_with_text(...)`).
    #[inline]
    pub fn create_big_with_text<S: Into<AzString>>(text: S) -> Self {
        Self::create_big().with_child(Self::create_text_do_not_use_without_block_level_wrapper(
            text,
        ))
    }

    /// Creates an empty `<bdi>` bidirectional-isolate element.
    ///
    /// # Returns
    ///
    /// A new `Dom` instance initialized via `create_bdi` (for example `Dom::create_bdi(...)`).
    #[inline]
    #[must_use]
    pub fn create_bdi() -> Self {
        Self::create_node(NodeType::Bdi)
    }

    /// Creates a `<bdi>` bidirectional-isolate element containing `text`.
    ///
    /// # Arguments
    ///
    /// * `text` - Text content string (for example `"Hello, world!"`).
    ///
    /// # Returns
    ///
    /// A new `Dom` instance initialized via `create_bdi_with_text` (for example `Dom::create_bdi_with_text(...)`).
    #[inline]
    pub fn create_bdi_with_text<S: Into<AzString>>(text: S) -> Self {
        Self::create_bdi().with_child(Self::create_text_do_not_use_without_block_level_wrapper(
            text,
        ))
    }

    /// Creates a self-closing `<wbr>` line-break opportunity element.
    ///
    /// # Returns
    ///
    /// A new `Dom` instance initialized via `create_wbr` (for example `Dom::create_wbr(...)`).
    #[inline]
    #[must_use]
    pub fn create_wbr() -> Self {
        Self::create_node(NodeType::Wbr)
    }

    /// Creates an empty `<ruby>` annotation container element.
    ///
    /// # Returns
    ///
    /// A new `Dom` instance initialized via `create_ruby` (for example `Dom::create_ruby(...)`).
    #[inline]
    #[must_use]
    pub fn create_ruby() -> Self {
        Self::create_node(NodeType::Ruby)
    }

    /// Creates an empty `<rt>` ruby text annotation element.
    ///
    /// # Returns
    ///
    /// A new `Dom` instance initialized via `create_rt` (for example `Dom::create_rt(...)`).
    #[inline]
    #[must_use]
    pub fn create_rt() -> Self {
        Self::create_node(NodeType::Rt)
    }

    /// Creates an `<rt>` ruby text annotation element containing `text`.
    ///
    /// # Arguments
    ///
    /// * `text` - Text content string (for example `"Hello, world!"`).
    ///
    /// # Returns
    ///
    /// A new `Dom` instance initialized via `create_rt_with_text` (for example `Dom::create_rt_with_text(...)`).
    #[inline]
    pub fn create_rt_with_text<S: Into<AzString>>(text: S) -> Self {
        Self::create_rt().with_child(Self::create_text_do_not_use_without_block_level_wrapper(
            text,
        ))
    }

    /// Creates an empty `<rtc>` ruby text container element.
    ///
    /// # Returns
    ///
    /// A new `Dom` instance initialized via `create_rtc` (for example `Dom::create_rtc(...)`).
    #[inline]
    #[must_use]
    pub fn create_rtc() -> Self {
        Self::create_node(NodeType::Rtc)
    }

    /// Creates an empty `<rp>` ruby fallback parenthesis element.
    ///
    /// # Returns
    ///
    /// A new `Dom` instance initialized via `create_rp` (for example `Dom::create_rp(...)`).
    #[inline]
    #[must_use]
    pub fn create_rp() -> Self {
        Self::create_node(NodeType::Rp)
    }

    /// Creates an `<rp>` ruby fallback parenthesis element containing `text`.
    ///
    /// # Arguments
    ///
    /// * `text` - Text content string (for example `"Hello, world!"`).
    ///
    /// # Returns
    ///
    /// A new `Dom` instance initialized via `create_rp_with_text` (for example `Dom::create_rp_with_text(...)`).
    #[inline]
    pub fn create_rp_with_text<S: Into<AzString>>(text: S) -> Self {
        Self::create_rp().with_child(Self::create_text_do_not_use_without_block_level_wrapper(
            text,
        ))
    }

    /// Creates a `<data>` element with machine-readable `value` attribute.
    ///
    /// # Arguments
    ///
    /// * `value` - Value string (for example `"Hello"`).
    ///
    /// # Returns
    ///
    /// A new `Dom` instance initialized via `create_data` (for example `Dom::create_data(...)`).
    #[inline]
    #[must_use]
    pub fn create_data(value: AzString) -> Self {
        Self::create_node(NodeType::Data).with_attribute(AttributeType::Value(value))
    }

    /// Creates a `<data>` element with machine-readable `value` and visible `text`.
    ///
    /// # Arguments
    ///
    /// * `value` - Value string (for example `"Hello"`).
    /// * `text` - Text content string (for example `"Hello, world!"`).
    ///
    /// # Returns
    ///
    /// A new `Dom` instance initialized via `create_data_with_text` (for example `Dom::create_data_with_text(...)`).
    #[inline]
    #[must_use]
    pub fn create_data_with_text(value: AzString, text: AzString) -> Self {
        Self::create_data(value).with_child(
            Self::create_text_do_not_use_without_block_level_wrapper(text),
        )
    }

    /// Creates an empty directory list element.
    ///
    /// **Note**: Deprecated in HTML5. Use `<ul>` instead.
    ///
    /// # Returns
    ///
    /// A new `Dom` instance initialized via `create_dir` (for example `Dom::create_dir(...)`).
    #[inline]
    #[must_use]
    pub fn create_dir() -> Self {
        Self::create_node(NodeType::Dir)
    }

    /// Creates an empty `<svg>` container element.
    ///
    /// # Returns
    ///
    /// A new `Dom` instance initialized via `create_svg` (for example `Dom::create_svg(...)`).
    #[inline]
    #[must_use]
    pub fn create_svg() -> Self {
        Self::create_node(NodeType::Svg)
    }

    /// Creates an `<a>` hyperlink element pointing to `href` with optional `label` and no extra accessibility metadata (prefer `create_a`).
    ///
    /// # Arguments
    ///
    /// * `href` - Href string (for example `"https://example.com"`).
    /// * `label` - Optional `OptionString` specifying label (pass `None` to use the default or omit).
    ///
    /// # Returns
    ///
    /// A new `Dom` instance initialized via `create_a_no_a11y` (for example `Dom::create_a_no_a11y(...)`).
    #[inline]
    #[must_use]
    pub fn create_a_no_a11y(href: AzString, label: OptionString) -> Self {
        let mut link = Self::create_node(NodeType::A).with_attribute(AttributeType::Href(href));
        if let OptionString::Some(text) = label {
            link = link.with_child(Self::create_text_do_not_use_without_block_level_wrapper(
                text,
            ));
        }
        link
    }

    /// Creates a `<button>` element with label `text` and no extra accessibility metadata (prefer `create_button`).
    ///
    /// # Arguments
    ///
    /// * `text` - Text content string (for example `"Hello, world!"`).
    ///
    /// # Returns
    ///
    /// A new `Dom` instance initialized via `create_button_no_a11y` (for example `Dom::create_button_no_a11y(...)`).
    #[inline]
    #[must_use]
    pub fn create_button_no_a11y(text: AzString) -> Self {
        Self::create_node(NodeType::Button).with_child(
            Self::create_text_do_not_use_without_block_level_wrapper(text),
        )
    }

    /// Creates a `<label>` element for control `for_id` with `text` and no extra accessibility metadata (prefer `create_label`).
    ///
    /// # Arguments
    ///
    /// * `for_id` - For id string (for example `"Hello"`).
    /// * `text` - Text content string (for example `"Hello, world!"`).
    ///
    /// # Returns
    ///
    /// A new `Dom` instance initialized via `create_label_no_a11y` (for example `Dom::create_label_no_a11y(...)`).
    #[inline]
    #[must_use]
    pub fn create_label_no_a11y(for_id: AzString, text: AzString) -> Self {
        Self::create_node(NodeType::Label)
            .with_attribute(AttributeType::Custom(AttributeNameValue {
                attr_name: "for".into(),
                value: for_id,
            }))
            .with_child(Self::create_text_do_not_use_without_block_level_wrapper(
                text,
            ))
    }

    /// Creates an `<input>` form element with `input_type`, `name`, and `label` without extra accessibility metadata (prefer `create_input`).
    ///
    /// # Arguments
    ///
    /// * `input_type` - Input type string (for example `"Hello"`).
    /// * `name` - Identifier or symbolic name string (for example `"main"`).
    /// * `label` - Visible display label string (for example `"Submit"`).
    ///
    /// # Returns
    ///
    /// A new `Dom` instance initialized via `create_input_no_a11y` (for example `Dom::create_input_no_a11y(...)`).
    #[inline]
    #[must_use]
    pub fn create_input_no_a11y(input_type: AzString, name: AzString, label: AzString) -> Self {
        Self::create_node(NodeType::Input)
            .with_attribute(AttributeType::InputType(input_type))
            .with_attribute(AttributeType::Name(name))
            .with_attribute(AttributeType::AriaLabel(label))
    }

    /// Creates a `<textarea>` form control with `name` and `label` without extra accessibility metadata (prefer `create_textarea`).
    ///
    /// # Arguments
    ///
    /// * `name` - Identifier or symbolic name string (for example `"main"`).
    /// * `label` - Visible display label string (for example `"Submit"`).
    ///
    /// # Returns
    ///
    /// A new `Dom` instance initialized via `create_textarea_no_a11y` (for example `Dom::create_textarea_no_a11y(...)`).
    #[inline]
    #[must_use]
    pub fn create_textarea_no_a11y(name: AzString, label: AzString) -> Self {
        Self::create_node(NodeType::TextArea)
            .with_attribute(AttributeType::Name(name))
            .with_attribute(AttributeType::AriaLabel(label))
    }

    /// Creates a `<select>` dropdown named `name` with `label` and no extra accessibility metadata (prefer `create_select`).
    ///
    /// # Arguments
    ///
    /// * `name` - Identifier or symbolic name string (for example `"main"`).
    /// * `label` - Visible display label string (for example `"Submit"`).
    ///
    /// # Returns
    ///
    /// A new `Dom` instance initialized via `create_select_no_a11y` (for example `Dom::create_select_no_a11y(...)`).
    #[inline]
    #[must_use]
    pub fn create_select_no_a11y(name: AzString, label: AzString) -> Self {
        Self::create_node(NodeType::Select)
            .with_attribute(AttributeType::Name(name))
            .with_attribute(AttributeType::AriaLabel(label))
    }

    /// Creates an `<option>` item (`value`, `text`) without extra accessibility metadata (prefer `create_option`).
    ///
    /// # Arguments
    ///
    /// * `value` - Value string (for example `"Hello"`).
    /// * `text` - Text content string (for example `"Hello, world!"`).
    ///
    /// # Returns
    ///
    /// A new `Dom` instance initialized via `create_option_no_a11y` (for example `Dom::create_option_no_a11y(...)`).
    #[inline]
    #[must_use]
    pub fn create_option_no_a11y(value: AzString, text: AzString) -> Self {
        Self::create_node(NodeType::SelectOption)
            .with_attribute(AttributeType::Value(value))
            .with_child(Self::create_text_do_not_use_without_block_level_wrapper(
                text,
            ))
    }

    /// Creates an `<option>` item for `<select>` with `value`, `text`, and accessibility metadata `aria`.
    ///
    /// # Arguments
    ///
    /// * `value` - Value string (for example `"Hello"`).
    /// * `text` - Text content string (for example `"Hello, world!"`).
    /// * `aria` - Aria parameter (`SmallAriaInfo`, passed as `SmallAriaInfo`).
    ///
    /// # Returns
    ///
    /// A new `Dom` instance initialized via `create_option` (for example `Dom::create_option(...)`).
    #[inline]
    #[allow(clippy::needless_pass_by_value)] // owned azul C-ABI value taken by value (FFI ownership-transfer convention)
    #[must_use]
    pub fn create_option(value: AzString, text: AzString, aria: SmallAriaInfo) -> Self {
        Self::create_option_no_a11y(value, text).with_accessibility_info(aria.to_full_info())
    }

    /// Creates a `<ul>` unordered list element.
    ///
    /// # Returns
    ///
    /// A new `Dom` instance initialized via `create_ul` (for example `Dom::create_ul(...)`).
    #[inline]
    #[must_use]
    pub fn create_ul() -> Self {
        Self::create_node(NodeType::Ul)
    }

    /// Creates an `<ol>` ordered list element.
    ///
    /// # Returns
    ///
    /// A new `Dom` instance initialized via `create_ol` (for example `Dom::create_ol(...)`).
    #[inline]
    #[must_use]
    pub fn create_ol() -> Self {
        Self::create_node(NodeType::Ol)
    }

    /// Creates an empty `<li>` list item element.
    ///
    /// # Returns
    ///
    /// A new `Dom` instance initialized via `create_li` (for example `Dom::create_li(...)`).
    #[inline]
    #[must_use]
    pub fn create_li() -> Self {
        Self::create_node(NodeType::Li)
    }

    /// Creates an empty `<table>` element without extra accessibility metadata (prefer `create_table`).
    ///
    /// # Returns
    ///
    /// A new `Dom` instance initialized via `create_table_no_a11y` (for example `Dom::create_table_no_a11y(...)`).
    #[inline]
    #[must_use]
    pub fn create_table_no_a11y() -> Self {
        Self::create_node(NodeType::Table)
    }

    /// Creates a `<caption>` table caption element.
    ///
    /// # Returns
    ///
    /// A new `Dom` instance initialized via `create_caption` (for example `Dom::create_caption(...)`).
    #[inline]
    #[must_use]
    pub fn create_caption() -> Self {
        Self::create_node(NodeType::Caption)
    }

    /// Creates a `<thead>` table header group element.
    ///
    /// # Returns
    ///
    /// A new `Dom` instance initialized via `create_thead` (for example `Dom::create_thead(...)`).
    #[inline]
    #[must_use]
    pub fn create_thead() -> Self {
        Self::create_node(NodeType::THead)
    }

    /// Creates a `<tbody>` table body group element.
    ///
    /// # Returns
    ///
    /// A new `Dom` instance initialized via `create_tbody` (for example `Dom::create_tbody(...)`).
    #[inline]
    #[must_use]
    pub fn create_tbody() -> Self {
        Self::create_node(NodeType::TBody)
    }

    /// Creates a `<tfoot>` table footer group element.
    ///
    /// # Returns
    ///
    /// A new `Dom` instance initialized via `create_tfoot` (for example `Dom::create_tfoot(...)`).
    #[inline]
    #[must_use]
    pub fn create_tfoot() -> Self {
        Self::create_node(NodeType::TFoot)
    }

    /// Creates a table row element.
    ///
    /// # Returns
    ///
    /// A new `Dom` instance initialized via `create_tr` (for example `Dom::create_tr(...)`).
    #[inline]
    #[must_use]
    pub fn create_tr() -> Self {
        Self::create_node(NodeType::Tr)
    }

    /// Creates an empty `<th>` table header cell (set `scope` to `"col"` or `"row"` for accessibility).
    ///
    /// # Returns
    ///
    /// A new `Dom` instance initialized via `create_th` (for example `Dom::create_th(...)`).
    #[inline]
    #[must_use]
    pub fn create_th() -> Self {
        Self::create_node(NodeType::Th)
    }

    /// Creates a table data cell element.
    ///
    /// # Returns
    ///
    /// A new `Dom` instance initialized via `create_td` (for example `Dom::create_td(...)`).
    #[inline]
    #[must_use]
    pub fn create_td() -> Self {
        Self::create_node(NodeType::Td)
    }

    /// Creates a form element without accessibility information.
    ///
    /// Prefer `create_form` so that screen readers can announce the form's purpose.
    ///
    /// # Returns
    ///
    /// A new `Dom` instance initialized via `create_form_no_a11y` (for example `Dom::create_form_no_a11y(...)`).
    #[inline]
    #[must_use]
    pub fn create_form_no_a11y() -> Self {
        Self::create_node(NodeType::Form)
    }

    /// Creates a `<form>` element with accessibility metadata `aria`.
    ///
    /// # Arguments
    ///
    /// * `aria` - Aria parameter (`SmallAriaInfo`, passed as `SmallAriaInfo`).
    ///
    /// # Returns
    ///
    /// A new `Dom` instance initialized via `create_form` (for example `Dom::create_form(...)`).
    #[inline]
    #[allow(clippy::needless_pass_by_value)] // owned azul C-ABI value taken by value (FFI ownership-transfer convention)
    #[must_use]
    pub fn create_form(aria: SmallAriaInfo) -> Self {
        Self::create_form_no_a11y().with_accessibility_info(aria.to_full_info())
    }

    /// Creates a fieldset element for grouping form controls without accessibility info.
    ///
    /// Prefer `create_fieldset` so that screen readers can announce the group's purpose.
    ///
    /// # Returns
    ///
    /// A new `Dom` instance initialized via `create_fieldset_no_a11y` (for example `Dom::create_fieldset_no_a11y(...)`).
    #[inline]
    #[must_use]
    pub fn create_fieldset_no_a11y() -> Self {
        Self::create_node(NodeType::FieldSet)
    }

    /// Creates a `<fieldset>` form-group element with accessibility metadata `aria` (should start with a `<legend>`).
    ///
    /// # Arguments
    ///
    /// * `aria` - Aria parameter (`SmallAriaInfo`, passed as `SmallAriaInfo`).
    ///
    /// # Returns
    ///
    /// A new `Dom` instance initialized via `create_fieldset` (for example `Dom::create_fieldset(...)`).
    #[inline]
    #[allow(clippy::needless_pass_by_value)] // owned azul C-ABI value taken by value (FFI ownership-transfer convention)
    #[must_use]
    pub fn create_fieldset(aria: SmallAriaInfo) -> Self {
        Self::create_fieldset_no_a11y().with_accessibility_info(aria.to_full_info())
    }

    /// Creates a legend element without accessibility information.
    ///
    /// Prefer `create_legend` so that the legend's accessible name is explicit.
    ///
    /// # Returns
    ///
    /// A new `Dom` instance initialized via `create_legend_no_a11y` (for example `Dom::create_legend_no_a11y(...)`).
    #[inline]
    #[must_use]
    pub fn create_legend_no_a11y() -> Self {
        Self::create_node(NodeType::Legend)
    }

    /// Creates a `<legend>` element (used as the first child of `<fieldset>`) with accessibility metadata `aria`.
    ///
    /// # Arguments
    ///
    /// * `aria` - Aria parameter (`SmallAriaInfo`, passed as `SmallAriaInfo`).
    ///
    /// # Returns
    ///
    /// A new `Dom` instance initialized via `create_legend` (for example `Dom::create_legend(...)`).
    #[inline]
    #[allow(clippy::needless_pass_by_value)] // owned azul C-ABI value taken by value (FFI ownership-transfer convention)
    #[must_use]
    pub fn create_legend(aria: SmallAriaInfo) -> Self {
        Self::create_legend_no_a11y().with_accessibility_info(aria.to_full_info())
    }

    /// Creates an `<hr>` thematic break element.
    ///
    /// # Returns
    ///
    /// A new `Dom` instance initialized via `create_hr` (for example `Dom::create_hr(...)`).
    #[inline]
    #[must_use]
    pub fn create_hr() -> Self {
        Self::create_node(NodeType::Hr)
    }

    /// Creates THE canonical page-break element: a zero-size block with
    /// `break-before: page`, carrying the `__azul-native-pagebreak` class.
    ///
    /// This is the one break element the pagination estimator and a screen
    /// DOM treat identically (see `pagination_to_dom_breaks` in
    /// azul-layout): an application materializes an estimated break by
    /// inserting this node at the returned child-index path, and the layout
    /// of the surrounding content does not move - the element is an empty
    /// block with no margins, borders or padding, so sibling margins keep
    /// collapsing through it exactly as they did without it.
    ///
    /// The XML pipeline's `<pagebreak/>` builtin renders the equivalent
    /// element.
    #[must_use]
    pub fn create_page_break() -> Self {
        Self::create_node(NodeType::PageBreak)
    }

    // Additional Element Constructors

    /// Creates an `<address>` contact-information element.
    ///
    /// # Returns
    ///
    /// A new `Dom` instance initialized via `create_address` (for example `Dom::create_address(...)`).
    #[inline]
    #[must_use]
    pub const fn create_address() -> Self {
        Self {
            root: NodeData::create_node(NodeType::Address),
            children: DomVec::from_const_slice(&[]),
            css: azul_css::css::CssVec::from_const_slice(&[]),
            estimated_total_children: 0,
        }
    }

    /// Creates a `<dl>` description list element.
    ///
    /// # Returns
    ///
    /// A new `Dom` instance initialized via `create_dl` (for example `Dom::create_dl(...)`).
    #[inline]
    #[must_use]
    pub const fn create_dl() -> Self {
        Self {
            root: NodeData::create_node(NodeType::Dl),
            children: DomVec::from_const_slice(&[]),
            css: azul_css::css::CssVec::from_const_slice(&[]),
            estimated_total_children: 0,
        }
    }

    /// Creates a `<dt>` description-term element (used inside `<dl>`).
    ///
    /// # Returns
    ///
    /// A new `Dom` instance initialized via `create_dt` (for example `Dom::create_dt(...)`).
    #[inline]
    #[must_use]
    pub const fn create_dt() -> Self {
        Self {
            root: NodeData::create_node(NodeType::Dt),
            children: DomVec::from_const_slice(&[]),
            css: azul_css::css::CssVec::from_const_slice(&[]),
            estimated_total_children: 0,
        }
    }

    /// Creates a `<dd>` description-details element (used inside `<dl>`).
    ///
    /// # Returns
    ///
    /// A new `Dom` instance initialized via `create_dd` (for example `Dom::create_dd(...)`).
    #[inline]
    #[must_use]
    pub const fn create_dd() -> Self {
        Self {
            root: NodeData::create_node(NodeType::Dd),
            children: DomVec::from_const_slice(&[]),
            css: azul_css::css::CssVec::from_const_slice(&[]),
            estimated_total_children: 0,
        }
    }

    /// Creates a table column group element.
    ///
    /// # Returns
    ///
    /// A new `Dom` instance initialized via `create_colgroup` (for example `Dom::create_colgroup(...)`).
    #[inline]
    #[must_use]
    pub const fn create_colgroup() -> Self {
        Self {
            root: NodeData::create_node(NodeType::ColGroup),
            children: DomVec::from_const_slice(&[]),
            css: azul_css::css::CssVec::from_const_slice(&[]),
            estimated_total_children: 0,
        }
    }

    /// Creates a table column element.
    ///
    /// # Arguments
    ///
    /// * `span` - Span value as `i32` (for example `0` or `-1`).
    ///
    /// # Returns
    ///
    /// A new `Dom` instance initialized via `create_col` (for example `Dom::create_col(...)`).
    #[inline]
    #[must_use]
    pub fn create_col(span: i32) -> Self {
        Self::create_node(NodeType::Col).with_attribute(AttributeType::ColSpan(span))
    }

    /// Creates an `<optgroup>` element with visible `label` and no extra accessibility metadata (prefer `create_optgroup`).
    ///
    /// # Arguments
    ///
    /// * `label` - Visible display label string (for example `"Submit"`).
    ///
    /// # Returns
    ///
    /// A new `Dom` instance initialized via `create_optgroup_no_a11y` (for example `Dom::create_optgroup_no_a11y(...)`).
    #[inline]
    #[must_use]
    pub fn create_optgroup_no_a11y(label: AzString) -> Self {
        Self::create_node(NodeType::OptGroup).with_attribute(AttributeType::AriaLabel(label))
    }

    /// Creates an `<optgroup>` element with visible `label` and accessibility metadata `aria`.
    ///
    /// # Arguments
    ///
    /// * `label` - Visible display label string (for example `"Submit"`).
    /// * `aria` - Aria parameter (`SmallAriaInfo`, passed as `SmallAriaInfo`).
    ///
    /// # Returns
    ///
    /// A new `Dom` instance initialized via `create_optgroup` (for example `Dom::create_optgroup(...)`).
    #[inline]
    #[allow(clippy::needless_pass_by_value)] // owned azul C-ABI value taken by value (FFI ownership-transfer convention)
    #[must_use]
    pub fn create_optgroup(label: AzString, aria: SmallAriaInfo) -> Self {
        Self::create_optgroup_no_a11y(label).with_accessibility_info(aria.to_full_info())
    }

    /// Creates an empty `<q>` inline quotation element.
    ///
    /// # Returns
    ///
    /// A new `Dom` instance initialized via `create_q` (for example `Dom::create_q(...)`).
    #[inline]
    #[must_use]
    pub const fn create_q() -> Self {
        Self {
            root: NodeData::create_node(NodeType::Q),
            children: DomVec::from_const_slice(&[]),
            css: azul_css::css::CssVec::from_const_slice(&[]),
            estimated_total_children: 0,
        }
    }

    /// Creates an empty acronym element.
    ///
    /// **Note**: Deprecated in HTML5. Consider using `create_abbr()` instead.
    ///
    /// # Returns
    ///
    /// A new `Dom` instance initialized via `create_acronym` (for example `Dom::create_acronym(...)`).
    #[inline]
    #[must_use]
    pub const fn create_acronym() -> Self {
        Self {
            root: NodeData::create_node(NodeType::Acronym),
            children: DomVec::from_const_slice(&[]),
            css: azul_css::css::CssVec::from_const_slice(&[]),
            estimated_total_children: 0,
        }
    }

    /// Creates an acronym element with text.
    ///
    /// **Note**: Deprecated in HTML5. Consider using `create_abbr_with_title()` instead.
    ///
    /// # Arguments
    ///
    /// * `text` - Text content string (for example `"Hello, world!"`).
    ///
    /// # Returns
    ///
    /// A new `Dom` instance initialized via `create_acronym_with_text` (for example `Dom::create_acronym_with_text(...)`).
    #[inline]
    pub fn create_acronym_with_text<S: Into<AzString>>(text: S) -> Self {
        Self::create_acronym().with_child(Self::create_text_do_not_use_without_block_level_wrapper(
            text,
        ))
    }

    /// Creates a menu element without accessibility information.
    ///
    /// Prefer `create_menu` so that the menu's purpose is announced.
    ///
    /// # Returns
    ///
    /// A new `Dom` instance initialized via `create_menu_no_a11y` (for example `Dom::create_menu_no_a11y(...)`).
    #[inline]
    #[must_use]
    pub const fn create_menu_no_a11y() -> Self {
        Self {
            root: NodeData::create_node(NodeType::Menu),
            children: DomVec::from_const_slice(&[]),
            css: azul_css::css::CssVec::from_const_slice(&[]),
            estimated_total_children: 0,
        }
    }

    /// Creates a `<menu>` command list element with accessibility metadata `aria`.
    ///
    /// # Arguments
    ///
    /// * `aria` - Aria parameter (`SmallAriaInfo`, passed as `SmallAriaInfo`).
    ///
    /// # Returns
    ///
    /// A new `Dom` instance initialized via `create_menu` (for example `Dom::create_menu(...)`).
    #[inline]
    #[allow(clippy::needless_pass_by_value)] // owned azul C-ABI value taken by value (FFI ownership-transfer convention)
    #[must_use]
    pub fn create_menu(aria: SmallAriaInfo) -> Self {
        Self::create_menu_no_a11y().with_accessibility_info(aria.to_full_info())
    }

    /// Creates an empty menu item element without accessibility information.
    ///
    /// Prefer `create_menuitem` so that the menu item's purpose is announced.
    ///
    /// # Returns
    ///
    /// A new `Dom` instance initialized via `create_menuitem_no_a11y` (for example `Dom::create_menuitem_no_a11y(...)`).
    #[inline]
    #[must_use]
    pub const fn create_menuitem_no_a11y() -> Self {
        Self {
            root: NodeData::create_node(NodeType::MenuItem),
            children: DomVec::from_const_slice(&[]),
            css: azul_css::css::CssVec::from_const_slice(&[]),
            estimated_total_children: 0,
        }
    }

    /// Creates an empty `<menuitem>` element with accessibility metadata `aria`.
    ///
    /// # Arguments
    ///
    /// * `aria` - Aria parameter (`SmallAriaInfo`, passed as `SmallAriaInfo`).
    ///
    /// # Returns
    ///
    /// A new `Dom` instance initialized via `create_menuitem` (for example `Dom::create_menuitem(...)`).
    #[inline]
    #[allow(clippy::needless_pass_by_value)] // owned azul C-ABI value taken by value (FFI ownership-transfer convention)
    #[must_use]
    pub fn create_menuitem(aria: SmallAriaInfo) -> Self {
        Self::create_menuitem_no_a11y().with_accessibility_info(aria.to_full_info())
    }

    /// Creates a menu item element with text but without accessibility information.
    ///
    /// Prefer `Dom::create_menuitem_with_text` so that screen readers get a
    /// distinct accessible name in addition to the visible text.
    ///
    /// # Arguments
    ///
    /// * `text` - Text content string (for example `"Hello, world!"`).
    ///
    /// # Returns
    ///
    /// A new `Dom` instance initialized via `create_menuitem_with_text_no_a11y` (for example `Dom::create_menuitem_with_text_no_a11y(...)`).
    #[inline]
    pub fn create_menuitem_with_text_no_a11y<S: Into<AzString>>(text: S) -> Self {
        Self::create_menuitem_no_a11y().with_child(
            Self::create_text_do_not_use_without_block_level_wrapper(text),
        )
    }

    /// Creates a `<menuitem>` element with `text` and accessibility metadata `aria`.
    ///
    /// # Arguments
    ///
    /// * `text` - Text content string (for example `"Hello, world!"`).
    /// * `aria` - Aria parameter (`SmallAriaInfo`, passed as `SmallAriaInfo`).
    ///
    /// # Returns
    ///
    /// A new `Dom` instance initialized via `create_menuitem_with_text` (for example `Dom::create_menuitem_with_text(...)`).
    #[inline]
    #[allow(clippy::needless_pass_by_value)] // owned azul C-ABI value taken by value (FFI
                                             // ownership-transfer convention)
    pub fn create_menuitem_with_text<S: Into<AzString>>(text: S, aria: SmallAriaInfo) -> Self {
        Self::create_menuitem_with_text_no_a11y(text).with_accessibility_info(aria.to_full_info())
    }

    /// Creates an output element without accessibility information.
    ///
    /// Prefer `create_output` so that screen readers can announce the computed value's purpose.
    ///
    /// # Returns
    ///
    /// A new `Dom` instance initialized via `create_output_no_a11y` (for example `Dom::create_output_no_a11y(...)`).
    #[inline]
    #[must_use]
    pub const fn create_output_no_a11y() -> Self {
        Self {
            root: NodeData::create_node(NodeType::Output),
            children: DomVec::from_const_slice(&[]),
            css: azul_css::css::CssVec::from_const_slice(&[]),
            estimated_total_children: 0,
        }
    }

    /// Creates an `<output>` calculation/result element with accessibility metadata `aria`.
    ///
    /// # Arguments
    ///
    /// * `aria` - Aria parameter (`SmallAriaInfo`, passed as `SmallAriaInfo`).
    ///
    /// # Returns
    ///
    /// A new `Dom` instance initialized via `create_output` (for example `Dom::create_output(...)`).
    #[inline]
    #[allow(clippy::needless_pass_by_value)] // owned azul C-ABI value taken by value (FFI ownership-transfer convention)
    #[must_use]
    pub fn create_output(aria: SmallAriaInfo) -> Self {
        Self::create_output_no_a11y().with_accessibility_info(aria.to_full_info())
    }

    /// Creates a `<progress>` indicator (`value`, `max`) without accessibility metadata (prefer `create_progress`).
    ///
    /// # Arguments
    ///
    /// * `value` - Value value as `f32` (for example `1.0`).
    /// * `max` - Max value as `f32` (for example `1.0`).
    ///
    /// # Returns
    ///
    /// A new `Dom` instance initialized via `create_progress_no_a11y` (for example `Dom::create_progress_no_a11y(...)`).
    #[inline]
    #[must_use]
    pub fn create_progress_no_a11y(value: f32, max: f32) -> Self {
        Self::create_node(NodeType::Progress)
            .with_attribute(AttributeType::Custom(AttributeNameValue {
                attr_name: "value".into(),
                value: value.to_string().into(),
            }))
            .with_attribute(AttributeType::Custom(AttributeNameValue {
                attr_name: "max".into(),
                value: max.to_string().into(),
            }))
    }

    /// Creates a `<progress>` indicator element with progress values and accessibility metadata `aria`.
    ///
    /// # Arguments
    ///
    /// * `aria` - Aria parameter (`ProgressAriaInfo`, passed as `ProgressAriaInfo`).
    ///
    /// # Returns
    ///
    /// A new `Dom` instance initialized via `create_progress` (for example `Dom::create_progress(...)`).
    #[inline]
    #[allow(clippy::needless_pass_by_value)] // owned azul C-ABI value taken by value (FFI ownership-transfer convention)
    #[must_use]
    pub fn create_progress(aria: ProgressAriaInfo) -> Self {
        let mut node = Self::create_node(NodeType::Progress);
        if !aria.indeterminate {
            if let azul_css::OptionF32::Some(v) = aria.current_value {
                node = node.with_attribute(AttributeType::Custom(AttributeNameValue {
                    attr_name: "value".into(),
                    value: v.to_string().into(),
                }));
            }
        }
        if let azul_css::OptionF32::Some(m) = aria.max {
            node = node.with_attribute(AttributeType::Custom(AttributeNameValue {
                attr_name: "max".into(),
                value: m.to_string().into(),
            }));
        }
        node.with_accessibility_info(aria.to_full_info())
    }

    /// Creates a `<meter>` gauge element (`value`, `min`, `max`) without accessibility metadata (prefer `create_meter`).
    ///
    /// # Arguments
    ///
    /// * `value` - Value value as `f32` (for example `1.0`).
    /// * `min` - Min value as `f32` (for example `1.0`).
    /// * `max` - Max value as `f32` (for example `1.0`).
    ///
    /// # Returns
    ///
    /// A new `Dom` instance initialized via `create_meter_no_a11y` (for example `Dom::create_meter_no_a11y(...)`).
    #[inline]
    #[must_use]
    pub fn create_meter_no_a11y(value: f32, min: f32, max: f32) -> Self {
        Self::create_node(NodeType::Meter)
            .with_attribute(AttributeType::Custom(AttributeNameValue {
                attr_name: "value".into(),
                value: value.to_string().into(),
            }))
            .with_attribute(AttributeType::Custom(AttributeNameValue {
                attr_name: "min".into(),
                value: min.to_string().into(),
            }))
            .with_attribute(AttributeType::Custom(AttributeNameValue {
                attr_name: "max".into(),
                value: max.to_string().into(),
            }))
    }

    /// Creates a `<meter>` gauge element with range and accessibility metadata `aria`.
    ///
    /// # Arguments
    ///
    /// * `aria` - Aria parameter (`MeterAriaInfo`, passed as `MeterAriaInfo`).
    ///
    /// # Returns
    ///
    /// A new `Dom` instance initialized via `create_meter` (for example `Dom::create_meter(...)`).
    #[inline]
    #[allow(clippy::needless_pass_by_value)] // owned azul C-ABI value taken by value (FFI ownership-transfer convention)
    #[must_use]
    pub fn create_meter(aria: MeterAriaInfo) -> Self {
        let mut node = Self::create_meter_no_a11y(aria.current_value, aria.min, aria.max);
        if let azul_css::OptionF32::Some(v) = aria.low {
            node = node.with_attribute(AttributeType::Custom(AttributeNameValue {
                attr_name: "low".into(),
                value: v.to_string().into(),
            }));
        }
        if let azul_css::OptionF32::Some(v) = aria.high {
            node = node.with_attribute(AttributeType::Custom(AttributeNameValue {
                attr_name: "high".into(),
                value: v.to_string().into(),
            }));
        }
        if let azul_css::OptionF32::Some(v) = aria.optimum {
            node = node.with_attribute(AttributeType::Custom(AttributeNameValue {
                attr_name: "optimum".into(),
                value: v.to_string().into(),
            }));
        }
        node.with_accessibility_info(aria.to_full_info())
    }

    /// Creates a datalist element for input suggestions without accessibility information.
    ///
    /// Prefer `create_datalist` so that the suggestion list's purpose is announced.
    ///
    /// # Returns
    ///
    /// A new `Dom` instance initialized via `create_datalist_no_a11y` (for example `Dom::create_datalist_no_a11y(...)`).
    #[inline]
    #[must_use]
    pub const fn create_datalist_no_a11y() -> Self {
        Self {
            root: NodeData::create_node(NodeType::DataList),
            children: DomVec::from_const_slice(&[]),
            css: azul_css::css::CssVec::from_const_slice(&[]),
            estimated_total_children: 0,
        }
    }

    /// Creates a `<datalist>` autocomplete options element with accessibility metadata `aria`.
    ///
    /// # Arguments
    ///
    /// * `aria` - Aria parameter (`SmallAriaInfo`, passed as `SmallAriaInfo`).
    ///
    /// # Returns
    ///
    /// A new `Dom` instance initialized via `create_datalist` (for example `Dom::create_datalist(...)`).
    #[inline]
    #[allow(clippy::needless_pass_by_value)] // owned azul C-ABI value taken by value (FFI ownership-transfer convention)
    #[must_use]
    pub fn create_datalist(aria: SmallAriaInfo) -> Self {
        Self::create_datalist_no_a11y().with_accessibility_info(aria.to_full_info())
    }

    // Embedded Content Elements

    /// Creates an empty `<canvas>` element without accessibility metadata (prefer `create_canvas`).
    ///
    /// # Returns
    ///
    /// A new `Dom` instance initialized via `create_canvas_no_a11y` (for example `Dom::create_canvas_no_a11y(...)`).
    #[inline]
    #[must_use]
    pub const fn create_canvas_no_a11y() -> Self {
        Self {
            root: NodeData::create_node(NodeType::Canvas),
            children: DomVec::from_const_slice(&[]),
            css: azul_css::css::CssVec::from_const_slice(&[]),
            estimated_total_children: 0,
        }
    }

    /// Creates a `<canvas>` graphics element with accessibility metadata `aria`.
    ///
    /// # Arguments
    ///
    /// * `aria` - Aria parameter (`SmallAriaInfo`, passed as `SmallAriaInfo`).
    ///
    /// # Returns
    ///
    /// A new `Dom` instance initialized via `create_canvas` (for example `Dom::create_canvas(...)`).
    #[inline]
    #[allow(clippy::needless_pass_by_value)] // owned azul C-ABI value taken by value (FFI ownership-transfer convention)
    #[must_use]
    pub fn create_canvas(aria: SmallAriaInfo) -> Self {
        Self::create_canvas_no_a11y().with_accessibility_info(aria.to_full_info())
    }

    /// Creates an empty `<object>` embedded-content element.
    ///
    /// # Returns
    ///
    /// A new `Dom` instance initialized via `create_object` (for example `Dom::create_object(...)`).
    #[inline]
    #[must_use]
    pub const fn create_object() -> Self {
        Self {
            root: NodeData::create_node(NodeType::Object),
            children: DomVec::from_const_slice(&[]),
            css: azul_css::css::CssVec::from_const_slice(&[]),
            estimated_total_children: 0,
        }
    }

    /// Creates a `<param>` element with `name` and `value` attributes.
    ///
    /// # Arguments
    ///
    /// * `name` - Identifier or symbolic name string (for example `"main"`).
    /// * `value` - Value string (for example `"Hello"`).
    ///
    /// # Returns
    ///
    /// A new `Dom` instance initialized via `create_param` (for example `Dom::create_param(...)`).
    #[inline]
    #[must_use]
    pub fn create_param(name: AzString, value: AzString) -> Self {
        Self::create_node(NodeType::Param)
            .with_attribute(AttributeType::Name(name))
            .with_attribute(AttributeType::Value(value))
    }

    /// Creates an `<embed>` element for external content.
    ///
    /// # Returns
    ///
    /// A new `Dom` instance initialized via `create_embed` (for example `Dom::create_embed(...)`).
    #[inline]
    #[must_use]
    pub const fn create_embed() -> Self {
        Self {
            root: NodeData::create_node(NodeType::Embed),
            children: DomVec::from_const_slice(&[]),
            css: azul_css::css::CssVec::from_const_slice(&[]),
            estimated_total_children: 0,
        }
    }

    /// Creates an audio element without accessibility information.
    ///
    /// Prefer `create_audio` so that screen readers announce the audio's purpose.
    ///
    /// # Returns
    ///
    /// A new `Dom` instance initialized via `create_audio_no_a11y` (for example `Dom::create_audio_no_a11y(...)`).
    #[inline]
    #[must_use]
    pub const fn create_audio_no_a11y() -> Self {
        Self {
            root: NodeData::create_node(NodeType::Audio),
            children: DomVec::from_const_slice(&[]),
            css: azul_css::css::CssVec::from_const_slice(&[]),
            estimated_total_children: 0,
        }
    }

    /// Creates an `<audio>` element with accessibility metadata `aria`.
    ///
    /// # Arguments
    ///
    /// * `aria` - Aria parameter (`SmallAriaInfo`, passed as `SmallAriaInfo`).
    ///
    /// # Returns
    ///
    /// A new `Dom` instance initialized via `create_audio` (for example `Dom::create_audio(...)`).
    #[inline]
    #[allow(clippy::needless_pass_by_value)] // owned azul C-ABI value taken by value (FFI ownership-transfer convention)
    #[must_use]
    pub fn create_audio(aria: SmallAriaInfo) -> Self {
        Self::create_audio_no_a11y().with_accessibility_info(aria.to_full_info())
    }

    /// Creates a video element without accessibility information.
    ///
    /// Prefer `create_video` so that screen readers announce the video's purpose.
    ///
    /// # Returns
    ///
    /// A new `Dom` instance initialized via `create_video_no_a11y` (for example `Dom::create_video_no_a11y(...)`).
    #[inline]
    #[must_use]
    pub const fn create_video_no_a11y() -> Self {
        Self {
            root: NodeData::create_node(NodeType::Video),
            children: DomVec::from_const_slice(&[]),
            css: azul_css::css::CssVec::from_const_slice(&[]),
            estimated_total_children: 0,
        }
    }

    /// Creates a `<video>` media element with accessibility metadata `aria`.
    ///
    /// # Arguments
    ///
    /// * `aria` - Aria parameter (`SmallAriaInfo`, passed as `SmallAriaInfo`).
    ///
    /// # Returns
    ///
    /// A new `Dom` instance initialized via `create_video` (for example `Dom::create_video(...)`).
    #[inline]
    #[allow(clippy::needless_pass_by_value)] // owned azul C-ABI value taken by value (FFI ownership-transfer convention)
    #[must_use]
    pub fn create_video(aria: SmallAriaInfo) -> Self {
        Self::create_video_no_a11y().with_accessibility_info(aria.to_full_info())
    }

    /// Creates a `<source>` media element with `src` URL and `media_type` MIME type.
    ///
    /// # Arguments
    ///
    /// * `src` - Src string (for example `"Hello"`).
    /// * `media_type` - Media type string (for example `"Hello"`).
    ///
    /// # Returns
    ///
    /// A new `Dom` instance initialized via `create_source` (for example `Dom::create_source(...)`).
    #[inline]
    #[must_use]
    pub fn create_source(src: AzString, media_type: AzString) -> Self {
        Self::create_node(NodeType::Source)
            .with_attribute(AttributeType::Src(src))
            .with_attribute(AttributeType::Custom(AttributeNameValue {
                attr_name: "type".into(),
                value: media_type,
            }))
    }

    /// Creates a `<track>` media caption/subtitle element with WebVTT `src` URL and `kind`.
    ///
    /// # Arguments
    ///
    /// * `src` - Src string (for example `"Hello"`).
    /// * `kind` - Kind string (for example `"Hello"`).
    ///
    /// # Returns
    ///
    /// A new `Dom` instance initialized via `create_track` (for example `Dom::create_track(...)`).
    #[inline]
    #[must_use]
    pub fn create_track(src: AzString, kind: AzString) -> Self {
        Self::create_node(NodeType::Track)
            .with_attribute(AttributeType::Src(src))
            .with_attribute(AttributeType::Custom(AttributeNameValue {
                attr_name: "kind".into(),
                value: kind,
            }))
    }

    /// Creates a `<map>` image map container element.
    ///
    /// # Returns
    ///
    /// A new `Dom` instance initialized via `create_map` (for example `Dom::create_map(...)`).
    #[inline]
    #[must_use]
    pub const fn create_map() -> Self {
        Self {
            root: NodeData::create_node(NodeType::Map),
            children: DomVec::from_const_slice(&[]),
            css: azul_css::css::CssVec::from_const_slice(&[]),
            estimated_total_children: 0,
        }
    }

    /// Creates an area element for image map regions without accessibility information.
    ///
    /// Prefer `create_area` so that screen readers can announce the region's purpose.
    ///
    /// # Returns
    ///
    /// A new `Dom` instance initialized via `create_area_no_a11y` (for example `Dom::create_area_no_a11y(...)`).
    #[inline]
    #[must_use]
    pub const fn create_area_no_a11y() -> Self {
        Self {
            root: NodeData::create_node(NodeType::Area),
            children: DomVec::from_const_slice(&[]),
            css: azul_css::css::CssVec::from_const_slice(&[]),
            estimated_total_children: 0,
        }
    }

    /// Creates an `<area>` image-map region element with accessibility metadata `aria`.
    ///
    /// # Arguments
    ///
    /// * `aria` - Aria parameter (`SmallAriaInfo`, passed as `SmallAriaInfo`).
    ///
    /// # Returns
    ///
    /// A new `Dom` instance initialized via `create_area` (for example `Dom::create_area(...)`).
    #[inline]
    #[allow(clippy::needless_pass_by_value)] // owned azul C-ABI value taken by value (FFI ownership-transfer convention)
    #[must_use]
    pub fn create_area(aria: SmallAriaInfo) -> Self {
        Self::create_area_no_a11y().with_accessibility_info(aria.to_full_info())
    }

    // Metadata Elements

    /// Creates an empty `<title>` document-title element.
    ///
    /// # Returns
    ///
    /// A new `Dom` instance initialized via `create_title` (for example `Dom::create_title(...)`).
    #[inline]
    #[must_use]
    pub fn create_title() -> Self {
        Self::create_node(NodeType::Title)
    }

    /// Creates a `<title>` document-title element containing `text`.
    ///
    /// # Arguments
    ///
    /// * `text` - Text content string (for example `"Hello, world!"`).
    ///
    /// # Returns
    ///
    /// A new `Dom` instance initialized via `create_title_with_text` (for example `Dom::create_title_with_text(...)`).
    #[inline]
    pub fn create_title_with_text<S: Into<AzString>>(text: S) -> Self {
        Self::create_title().with_child(Self::create_text_do_not_use_without_block_level_wrapper(
            text,
        ))
    }

    /// Creates a `<meta>` document metadata element.
    ///
    /// # Returns
    ///
    /// A new `Dom` instance initialized via `create_meta` (for example `Dom::create_meta(...)`).
    #[inline]
    #[must_use]
    pub const fn create_meta() -> Self {
        Self {
            root: NodeData::create_node(NodeType::Meta),
            children: DomVec::from_const_slice(&[]),
            css: azul_css::css::CssVec::from_const_slice(&[]),
            estimated_total_children: 0,
        }
    }

    /// Creates an empty `<link>` external-resource element.
    ///
    /// # Returns
    ///
    /// A new `Dom` instance initialized via `create_link` (for example `Dom::create_link(...)`).
    #[inline]
    #[must_use]
    pub const fn create_link() -> Self {
        Self {
            root: NodeData::create_node(NodeType::Link),
            children: DomVec::from_const_slice(&[]),
            css: azul_css::css::CssVec::from_const_slice(&[]),
            estimated_total_children: 0,
        }
    }

    /// Creates a `<script>` element.
    ///
    /// # Returns
    ///
    /// A new `Dom` instance initialized via `create_script` (for example `Dom::create_script(...)`).
    #[inline]
    #[must_use]
    pub const fn create_script() -> Self {
        Self {
            root: NodeData::create_node(NodeType::Script),
            children: DomVec::from_const_slice(&[]),
            css: azul_css::css::CssVec::from_const_slice(&[]),
            estimated_total_children: 0,
        }
    }

    /// Creates an empty `<style>` element (prefer `with_component_css` for component stylesheets).
    ///
    /// # Returns
    ///
    /// A new `Dom` instance initialized via `create_style` (for example `Dom::create_style(...)`).
    #[inline]
    #[must_use]
    pub const fn create_style() -> Self {
        Self {
            root: NodeData::create_node(NodeType::Style),
            children: DomVec::from_const_slice(&[]),
            css: azul_css::css::CssVec::from_const_slice(&[]),
            estimated_total_children: 0,
        }
    }

    /// Creates a `<style>` element containing CSS `text` (prefer `with_component_css` for component stylesheets).
    ///
    /// # Arguments
    ///
    /// * `text` - Text content string (for example `"Hello, world!"`).
    ///
    /// # Returns
    ///
    /// A new `Dom` instance initialized via `create_style_with_text` (for example `Dom::create_style_with_text(...)`).
    #[inline]
    pub fn create_style_with_text<S: Into<AzString>>(text: S) -> Self {
        Self::create_style().with_child(Self::create_text_do_not_use_without_block_level_wrapper(
            text,
        ))
    }

    /// Creates a `<base>` element setting the document base URL to `href`.
    ///
    /// # Arguments
    ///
    /// * `href` - Href string (for example `"https://example.com"`).
    ///
    /// # Returns
    ///
    /// A new `Dom` instance initialized via `create_base` (for example `Dom::create_base(...)`).
    #[inline]
    #[must_use]
    pub fn create_base(href: AzString) -> Self {
        Self::create_node(NodeType::Base).with_attribute(AttributeType::Href(href))
    }

    // Advanced Constructors with Parameters

    /// Creates a `<th>` table header cell with `scope` (`"col"`, `"row"`, `"colgroup"`, or `"rowgroup"`) and `text`.
    ///
    /// # Arguments
    ///
    /// * `scope` - Scope string (for example `"Hello"`).
    /// * `text` - Text content string (for example `"Hello, world!"`).
    ///
    /// # Returns
    ///
    /// A new `Dom` instance initialized via `create_th_with_scope` (for example `Dom::create_th_with_scope(...)`).
    #[inline]
    #[must_use]
    pub fn create_th_with_scope(scope: AzString, text: AzString) -> Self {
        Self::create_node(NodeType::Th)
            .with_attribute(AttributeType::Scope(scope))
            .with_child(Self::create_text_do_not_use_without_block_level_wrapper(
                text,
            ))
    }

    /// Creates a `<td>` table data cell containing `text`.
    ///
    /// # Arguments
    ///
    /// * `text` - Text content string (for example `"Hello, world!"`).
    ///
    /// # Returns
    ///
    /// A new `Dom` instance initialized via `create_td_with_text` (for example `Dom::create_td_with_text(...)`).
    #[inline]
    pub fn create_td_with_text<S: Into<AzString>>(text: S) -> Self {
        Self::create_td().with_child(Self::create_text_do_not_use_without_block_level_wrapper(
            text,
        ))
    }

    /// Creates a `<th>` table header cell containing `text`.
    ///
    /// # Arguments
    ///
    /// * `text` - Text content string (for example `"Hello, world!"`).
    ///
    /// # Returns
    ///
    /// A new `Dom` instance initialized via `create_th_with_text` (for example `Dom::create_th_with_text(...)`).
    #[inline]
    pub fn create_th_with_text<S: Into<AzString>>(text: S) -> Self {
        Self::create_th().with_child(Self::create_text_do_not_use_without_block_level_wrapper(
            text,
        ))
    }

    /// Creates an `<li>` list item element containing `text`.
    ///
    /// # Arguments
    ///
    /// * `text` - Text content string (for example `"Hello, world!"`).
    ///
    /// # Returns
    ///
    /// A new `Dom` instance initialized via `create_li_with_text` (for example `Dom::create_li_with_text(...)`).
    #[inline]
    pub fn create_li_with_text<S: Into<AzString>>(text: S) -> Self {
        Self::create_li().with_child(Self::create_text_do_not_use_without_block_level_wrapper(
            text,
        ))
    }

    /// Creates a `<p>` paragraph element containing `text`.
    ///
    /// # Arguments
    ///
    /// * `text` - Text content string (for example `"Hello, world!"`).
    ///
    /// # Returns
    ///
    /// A new `Dom` instance initialized via `create_p_with_text` (for example `Dom::create_p_with_text(...)`).
    #[inline]
    pub fn create_p_with_text<S: Into<AzString>>(text: S) -> Self {
        Self::create_p().with_child(Self::create_text_do_not_use_without_block_level_wrapper(
            text,
        ))
    }

    /// Creates a `<div>` block container containing `text`. Attach styling, callbacks, and `tab_index` to this container rather than bare text leaves.
    ///
    /// # Arguments
    ///
    /// * `text` - Text content string (for example `"Hello, world!"`).
    ///
    /// # Returns
    ///
    /// A new `Dom` instance initialized via `create_div_with_text` (for example `Dom::create_div_with_text(...)`).
    #[inline]
    pub fn create_div_with_text<S: Into<AzString>>(text: S) -> Self {
        Self::create_div().with_child(Self::create_text_do_not_use_without_block_level_wrapper(
            text,
        ))
    }

    // Accessibility-Aware Constructors
    // These constructors require explicit accessibility information.
    // Use the `*_no_a11y` variants only as a deliberate escape hatch.

    /// Creates a `<button>` element with label `text` and accessibility metadata `aria`.
    ///
    /// # Arguments
    ///
    /// * `text` - Text content string (for example `"Hello, world!"`).
    /// * `aria` - Aria parameter (`SmallAriaInfo`, passed as `SmallAriaInfo`).
    ///
    /// # Returns
    ///
    /// A new `Dom` instance initialized via `create_button` (for example `Dom::create_button(...)`).
    #[inline]
    #[allow(clippy::needless_pass_by_value)] // owned azul C-ABI value taken by value (FFI
                                             // ownership-transfer convention)
    pub fn create_button<S: Into<AzString>>(text: S, aria: SmallAriaInfo) -> Self {
        let mut btn = Self::create_button_no_a11y(text.into());
        btn.root.set_accessibility_info(aria.to_full_info());
        btn
    }

    /// Creates an `<a>` hyperlink element pointing to `href` with `text` and accessibility metadata `aria`.
    ///
    /// # Arguments
    ///
    /// * `href` - Href string (for example `"https://example.com"`).
    /// * `text` - Text content string (for example `"Hello, world!"`).
    /// * `aria` - Aria parameter (`SmallAriaInfo`, passed as `SmallAriaInfo`).
    ///
    /// # Returns
    ///
    /// A new `Dom` instance initialized via `create_a` (for example `Dom::create_a(...)`).
    #[inline]
    #[allow(clippy::needless_pass_by_value)] // owned azul C-ABI value taken by value (FFI
                                             // ownership-transfer convention)
    pub fn create_a<S1: Into<AzString>, S2: Into<AzString>>(
        href: S1,
        text: S2,
        aria: SmallAriaInfo,
    ) -> Self {
        let mut link = Self::create_a_no_a11y(href.into(), OptionString::Some(text.into()));
        link.root.set_accessibility_info(aria.to_full_info());
        link
    }

    /// Creates an `<input>` form element with `input_type`, `name`, `label`, and accessibility metadata `aria`.
    ///
    /// # Arguments
    ///
    /// * `input_type` - Input type string (for example `"Hello"`).
    /// * `name` - Identifier or symbolic name string (for example `"main"`).
    /// * `label` - Visible display label string (for example `"Submit"`).
    /// * `aria` - Aria parameter (`SmallAriaInfo`, passed as `SmallAriaInfo`).
    ///
    /// # Returns
    ///
    /// A new `Dom` instance initialized via `create_input` (for example `Dom::create_input(...)`).
    #[inline]
    #[allow(clippy::needless_pass_by_value)] // owned azul C-ABI value taken by value (FFI
                                             // ownership-transfer convention)
    pub fn create_input<S1: Into<AzString>, S2: Into<AzString>, S3: Into<AzString>>(
        input_type: S1,
        name: S2,
        label: S3,
        aria: SmallAriaInfo,
    ) -> Self {
        let mut input = Self::create_input_no_a11y(input_type.into(), name.into(), label.into());
        input.root.set_accessibility_info(aria.to_full_info());
        input
    }

    /// Creates a `<textarea>` form control with `name`, `label`, and accessibility metadata `aria`.
    ///
    /// # Arguments
    ///
    /// * `name` - Identifier or symbolic name string (for example `"main"`).
    /// * `label` - Visible display label string (for example `"Submit"`).
    /// * `aria` - Aria parameter (`SmallAriaInfo`, passed as `SmallAriaInfo`).
    ///
    /// # Returns
    ///
    /// A new `Dom` instance initialized via `create_textarea` (for example `Dom::create_textarea(...)`).
    #[inline]
    #[allow(clippy::needless_pass_by_value)] // owned azul C-ABI value taken by value (FFI
                                             // ownership-transfer convention)
    pub fn create_textarea<S1: Into<AzString>, S2: Into<AzString>>(
        name: S1,
        label: S2,
        aria: SmallAriaInfo,
    ) -> Self {
        let mut textarea = Self::create_textarea_no_a11y(name.into(), label.into());
        textarea.root.set_accessibility_info(aria.to_full_info());
        textarea
    }

    /// Creates a `<select>` dropdown with `name`, `label`, and accessibility metadata `aria`.
    ///
    /// # Arguments
    ///
    /// * `name` - Identifier or symbolic name string (for example `"main"`).
    /// * `label` - Visible display label string (for example `"Submit"`).
    /// * `aria` - Aria parameter (`SmallAriaInfo`, passed as `SmallAriaInfo`).
    ///
    /// # Returns
    ///
    /// A new `Dom` instance initialized via `create_select` (for example `Dom::create_select(...)`).
    #[inline]
    #[allow(clippy::needless_pass_by_value)] // owned azul C-ABI value taken by value (FFI
                                             // ownership-transfer convention)
    pub fn create_select<S1: Into<AzString>, S2: Into<AzString>>(
        name: S1,
        label: S2,
        aria: SmallAriaInfo,
    ) -> Self {
        let mut select = Self::create_select_no_a11y(name.into(), label.into());
        select.root.set_accessibility_info(aria.to_full_info());
        select
    }

    /// Creates a `<table>` element with `caption` and accessibility metadata `aria`.
    ///
    /// # Arguments
    ///
    /// * `caption` - Caption string (for example `"Hello"`).
    /// * `aria` - Aria parameter (`SmallAriaInfo`, passed as `SmallAriaInfo`).
    ///
    /// # Returns
    ///
    /// A new `Dom` instance initialized via `create_table` (for example `Dom::create_table(...)`).
    #[inline]
    #[allow(clippy::needless_pass_by_value)] // owned azul C-ABI value taken by value (FFI
                                             // ownership-transfer convention)
    pub fn create_table<S: Into<AzString>>(caption: S, aria: SmallAriaInfo) -> Self {
        let mut table = Self::create_table_no_a11y().with_child(Self::create_caption().with_child(
            Self::create_text_do_not_use_without_block_level_wrapper(caption),
        ));
        table.root.set_accessibility_info(aria.to_full_info());
        table
    }

    /// Creates a `<label>` element for control `for_id` with `text` and accessibility metadata `aria`.
    ///
    /// # Arguments
    ///
    /// * `for_id` - For id string (for example `"Hello"`).
    /// * `text` - Text content string (for example `"Hello, world!"`).
    /// * `aria` - Aria parameter (`SmallAriaInfo`, passed as `SmallAriaInfo`).
    ///
    /// # Returns
    ///
    /// A new `Dom` instance initialized via `create_label` (for example `Dom::create_label(...)`).
    #[inline]
    #[allow(clippy::needless_pass_by_value)] // owned azul C-ABI value taken by value (FFI
                                             // ownership-transfer convention)
    pub fn create_label<S1: Into<AzString>, S2: Into<AzString>>(
        for_id: S1,
        text: S2,
        aria: SmallAriaInfo,
    ) -> Self {
        let mut label = Self::create_label_no_a11y(for_id.into(), text.into());
        label.root.set_accessibility_info(aria.to_full_info());
        label
    }

    /// Parse XML/XHTML string into a DOM
    ///
    /// This is a simple wrapper that parses XML and converts it to a DOM.
    /// For now, it just creates a text node with the content since full XML parsing
    /// requires the xml feature and more complex parsing logic.
    #[cfg(feature = "xml")]
    pub fn from_xml<S: AsRef<str>>(xml_str: S) -> Self {
        // TODO: Implement full XML parsing
        // For now, just create a text node showing that XML was loaded
        Self::create_text_do_not_use_without_block_level_wrapper(format!(
            "XML content loaded ({} bytes)",
            xml_str.as_ref().len()
        ))
    }

    /// Parse XML/XHTML string into a DOM (fallback without xml feature)
    #[cfg(not(feature = "xml"))]
    pub fn from_xml<S: AsRef<str>>(xml_str: S) -> Self {
        Self::create_text_do_not_use_without_block_level_wrapper(format!(
            "XML parsing requires 'xml' feature ({} bytes)",
            xml_str.as_ref().len()
        ))
    }

    /// Replaces `self` in-place with an empty `<div>` node and returns the previous `Dom` tree.
    ///
    /// # Returns
    ///
    /// Resulting `Dom` value from `Dom::swap_with_default`.
    // Swaps `self` with a default DOM, necessary for builder methods
    #[inline]
    #[must_use]
    pub const fn swap_with_default(&mut self) -> Self {
        let mut s = Self {
            root: NodeData::create_div(),
            children: DomVec::from_const_slice(&[]),
            css: azul_css::css::CssVec::from_const_slice(&[]),
            estimated_total_children: 0,
        };
        mem::swap(&mut s, self);
        s
    }

    /// AUDIT: recompute the authoritative descendant count (1 per descendant)
    /// from `children`, without mutating anything. Used by the debug-only
    /// consistency assertions in the builder methods so a stale
    /// `estimated_total_children` (from direct `children` mutation) is caught in
    /// tests before it can under-allocate the arena in
    /// `convert_dom_into_compact_dom`.
    #[must_use]
    pub fn recompute_estimated_total_children(&self) -> usize {
        self.children
            .iter()
            .map(|c| c.recompute_estimated_total_children() + 1)
            .sum()
    }

    /// Appends `child` as the last child of this DOM node (expanding flat builders if needed).
    ///
    /// # Arguments
    ///
    /// * `child` - Child `Dom` subtree to append (for example `Dom::create_text("Item")`).
    #[inline]
    pub fn add_child(&mut self, child: Self) {
        // A `Dom` that carries its tree flat (`DomBuilder::finish`) becomes the
        // tree it stands for before it takes or becomes a child.
        let mut child = child;
        child.expand_flat();
        self.expand_flat();
        // AUDIT: cheap ONE-LEVEL consistency check (O(child.children), not the
        // full O(subtree) recompute — `add_child` is a per-child hot path, so a
        // recursive assert would make debug DOM construction O(n^2)). Assuming
        // grandchildren are already consistent (they are when the tree is built
        // bottom-up), this catches a direct mutation of `child.children` that
        // skipped `fixup_children_estimated()`.
        debug_assert_eq!(
            child.estimated_total_children,
            child
                .children
                .iter()
                .map(|c| c.estimated_total_children + 1)
                .sum::<usize>(),
            "Dom.estimated_total_children desynced for added child; call \
             fixup_children_estimated() after mutating `children` directly",
        );
        let estimated = child.estimated_total_children;
        let mut v: DomVec = Vec::new().into();
        mem::swap(&mut v, &mut self.children);
        let mut v = v.into_library_owned_vec();
        v.push(child);
        self.children = v.into();
        self.estimated_total_children += estimated + 1;
    }

    /// Replaces this DOM node's direct children with `children` and updates `estimated_total_children`.
    ///
    /// # Arguments
    ///
    /// * `children` - Ordered list of child `Dom` subtrees (for example a `DomVec` of list items).
    #[inline]
    pub fn set_children(&mut self, children: DomVec) {
        // As in `add_child`: a flat child becomes its tree; the children this
        // `Dom` carried flat are the ones being replaced.
        let mut children = children;
        if children.iter().any(Self::is_flat) {
            // Through an owned vector: a list that is not library-allocated is copied
            // first instead of being written where it lies.
            let mut owned = children.into_library_owned_vec();
            for child in &mut owned {
                child.expand_flat();
            }
            children = owned.into();
        }
        if let Some(extra) = self.root.existing_extra_fields_mut() {
            extra.flat = None;
        }
        // AUDIT: one-level check per child (see `add_child`) — verifies each
        // child's own cached estimate is internally consistent before we trust
        // it, without an O(subtree) recompute.
        debug_assert!(
            children.iter().all(|c| c.estimated_total_children
                == c.children
                    .iter()
                    .map(|g| g.estimated_total_children + 1)
                    .sum::<usize>()),
            "Dom.estimated_total_children desynced in set_children; a child's own estimate was \
             stale — call fixup_children_estimated() first",
        );
        let children_estimated = children
            .iter()
            .map(|s| s.estimated_total_children + 1)
            .sum();
        self.children = children;
        self.estimated_total_children = children_estimated;
    }

    /// Clones this subtree preserving `children`, `css`, and counts while shallow-copying root data (`copy_special`).
    ///
    /// # Returns
    ///
    /// Resulting `Dom` value from `Dom::copy_except_for_root`.
    #[must_use]
    pub fn copy_except_for_root(&mut self) -> Self {
        Self {
            root: self.root.copy_special(),
            children: self.children.clone(),
            css: self.css.clone(),
            estimated_total_children: self.estimated_total_children,
        }
    }
    /// Returns the total node count in this subtree (`1 + estimated_total_children`).
    ///
    /// # Returns
    ///
    /// Computed `usize` result (for example `0` or `1`).
    #[must_use]
    pub const fn node_count(&self) -> usize {
        // `saturating_add`, not `+`. `estimated_total_children` is a PUBLIC
        // field, so a caller can put `usize::MAX` in it. With `+` that is a
        // panic in debug and a silent wrap to **0** in release — and 0 is the
        // worst available answer, because it reads as "this DOM is empty" and
        // every caller believes it. Saturating gives the same result for every
        // sane value and a defined, obviously-wrong-way-up one otherwise.
        self.estimated_total_children.saturating_add(1)
    }

    /// Push a parsed `Css` onto this Dom subtree's `.css` list (the
    /// `@scope`-like mechanism that `with_css(&str)` also feeds - a string
    /// parses to a `Css` and lands here). The cascade selector-matches every
    /// entry against the subtree; later pushes win at equal specificity.
    /// This is the low-level Css-struct entry point; prefer `with_css(&str)`.
    ///
    /// # Arguments
    ///
    /// * `css` - Css parameter (`Css`, passed as `Css`).
    pub fn add_component_css(&mut self, css: azul_css::css::Css) {
        let mut v = Vec::new().into();
        mem::swap(&mut v, &mut self.css);
        let mut v: Vec<azul_css::css::Css> = v.into_library_owned_vec();
        v.push(css);
        self.css = v.into();
    }

    /// Attaches a parsed `Css` stylesheet to this subtree and returns `self` (see `with_css` for unparsed CSS strings).
    ///
    /// # Arguments
    ///
    /// * `css` - Css parameter (`Css`, passed as `Css`).
    ///
    /// # Returns
    ///
    /// Updated `Dom` with `component css` configured, allowing chained builder calls.
    #[must_use]
    pub fn with_component_css(mut self, css: azul_css::css::Css) -> Self {
        self.add_component_css(css);
        self
    }

    /// Replace the subtree's entire component-level CSS list with the provided one. Use `add_component_css` / `with_component_css` for stacking; this is the wholesale-replace form.
    ///
    /// # Arguments
    ///
    /// * `css` - Css parameter (`CssVec`, passed as `CssVec`).
    pub fn set_component_css(&mut self, css: azul_css::css::CssVec) {
        self.css = css;
    }
    /// Replaces this DOM node's direct children with `children` and returns `self`.
    ///
    /// # Arguments
    ///
    /// * `children` - Ordered list of child `Dom` subtrees (for example a `DomVec` of list items).
    ///
    /// # Returns
    ///
    /// Updated `Dom` with `children` configured, allowing chained builder calls.
    #[inline]
    #[must_use]
    pub fn with_children(mut self, children: DomVec) -> Self {
        self.set_children(children);
        self
    }
    /// Appends `child` as the last child of this DOM node and returns `self`.
    ///
    /// # Arguments
    ///
    /// * `child` - Child `Dom` subtree to append (for example `Dom::create_text("Item")`).
    ///
    /// # Returns
    ///
    /// Updated `Dom` with `child` configured, allowing chained builder calls.
    #[inline]
    #[must_use]
    pub fn with_child(mut self, child: Self) -> Self {
        self.add_child(child);
        self
    }
    /// Sets this node's element variant (`NodeType`) and returns `self`.
    ///
    /// # Arguments
    ///
    /// * `node_type` - Node type parameter (`NodeType`, passed as `NodeType`).
    ///
    /// # Returns
    ///
    /// Updated `Dom` with `node type` configured, allowing chained builder calls.
    #[inline]
    #[must_use]
    pub fn with_node_type(mut self, node_type: NodeType) -> Self {
        self.root.set_node_type(node_type);
        self
    }
    /// Appends an HTML `id` selector attribute to this DOM node and returns `self`.
    ///
    /// # Arguments
    ///
    /// * `id` - Id string (for example `"main-panel"`).
    ///
    /// # Returns
    ///
    /// Updated `Dom` with `id` configured, allowing chained builder calls.
    #[inline]
    #[must_use]
    pub fn with_id(mut self, id: AzString) -> Self {
        self.root.add_id(id);
        self
    }

    /// Attach Fluent arguments to this DOM's root node - see
    /// `NodeData::set_fluent_args` for which text they apply to.
    ///
    /// # Arguments
    ///
    /// * `args` - Args parameter (`FluentArgKVVec`, passed as `FluentArgKVVec`).
    pub fn set_fluent_args<I: Into<FluentArgKVVec>>(&mut self, args: I) {
        self.root.set_fluent_args(args);
    }

    /// Inject a list of arguments for Fluent translations.
    ///
    /// # Arguments
    ///
    /// * `args` - Args parameter (`FluentArgKVVec`, passed as `FluentArgKVVec`).
    ///
    /// # Returns
    ///
    /// Updated `Dom` with `fluent args` configured, allowing chained builder calls.
    #[inline]
    #[must_use]
    pub fn with_fluent_args<I: Into<FluentArgKVVec>>(mut self, args: I) -> Self {
        self.set_fluent_args(args);
        self
    }

    /// Appends a CSS `class` name to this DOM node and returns `self`.
    ///
    /// # Arguments
    ///
    /// * `class` - Class string (for example `"primary-btn"`).
    ///
    /// # Returns
    ///
    /// Updated `Dom` with `class` configured, allowing chained builder calls.
    #[inline]
    #[must_use]
    pub fn with_class(mut self, class: AzString) -> Self {
        self.root.add_class(class);
        self
    }
    /// Attaches an event callback triggered on `event` with `data` and returns the updated `Dom`.
    ///
    /// # Arguments
    ///
    /// * `event` - Event filter determining when the callback triggers (for example `EventFilter::Hover(HoverEventFilter::MouseUp)`).
    /// * `data` - Caller-owned user state passed through to the callback via `RefAny` (for example `RefAny::new(MyState::default())`).
    /// * `callback` - Callback of type `CallbackType` invoked by `Dom::with_callback` (`CallbackType` callback wrapper).
    ///
    /// # Returns
    ///
    /// Updated `Dom` with `callback` configured, allowing chained builder calls.
    #[inline]
    #[must_use]
    pub fn with_callback<C: Into<CoreCallback>>(
        mut self,
        event: EventFilter,
        data: RefAny,
        callback: C,
    ) -> Self {
        self.root.add_callback(event, data, callback);
        self
    }
    /// Builder method to add a CSS property with optional conditions (hover, focus, active, etc.) to the root node.
    ///
    /// # Arguments
    ///
    /// * `prop` - Prop parameter (`CssPropertyWithConditions`, passed as `CssPropertyWithConditions`).
    ///
    /// # Returns
    ///
    /// Updated `Dom` with `css property` configured, allowing chained builder calls.
    #[inline]
    #[must_use]
    pub fn with_css_property(mut self, prop: CssPropertyWithConditions) -> Self {
        self.root.add_css_property(prop);
        self
    }
    /// Adds a CSS property with optional conditions (hover, focus, active, etc.) to the root node.
    ///
    /// # Arguments
    ///
    /// * `prop` - Prop parameter (`CssPropertyWithConditions`, passed as `CssPropertyWithConditions`).
    #[inline]
    pub fn add_css_property(&mut self, prop: CssPropertyWithConditions) {
        self.root.add_css_property(prop);
    }
    /// Appends a CSS `class` name to this DOM node in-place.
    ///
    /// # Arguments
    ///
    /// * `class` - Class string (for example `"primary-btn"`).
    #[inline]
    pub fn add_class(&mut self, class: AzString) {
        self.root.add_class(class);
    }
    /// Appends an event handler (`event`, `data`, `callback`) to this DOM node in-place.
    ///
    /// # Arguments
    ///
    /// * `event` - Event filter determining when the callback triggers (for example `EventFilter::Hover(HoverEventFilter::MouseUp)`).
    /// * `data` - Caller-owned user state passed through to the callback via `RefAny` (for example `RefAny::new(MyState::default())`).
    /// * `callback` - Callback of type `CallbackType` invoked by `Dom::add_callback` (`CallbackType` callback wrapper).
    #[inline]
    pub fn add_callback<C: Into<CoreCallback>>(
        &mut self,
        event: EventFilter,
        data: RefAny,
        callback: C,
    ) {
        self.root.add_callback(event, data, callback);
    }
    /// Sets the node's keyboard `TabIndex` focus rule in-place.
    ///
    /// # Arguments
    ///
    /// * `tab_index` - Tab index parameter (`TabIndex`, passed as `TabIndex`).
    #[inline]
    pub const fn set_tab_index(&mut self, tab_index: TabIndex) {
        self.root.set_tab_index(tab_index);
    }
    /// Enables or disables `contenteditable` rich/plain editing behavior on this node in-place.
    ///
    /// # Arguments
    ///
    /// * `contenteditable` - Boolean flag controlling `contenteditable` (`true` or `false`).
    #[inline]
    pub const fn set_contenteditable(&mut self, contenteditable: bool) {
        self.root.set_contenteditable(contenteditable);
    }
    /// Sets the keyboard `TabIndex` focusability and tab order of this node and returns `self`.
    ///
    /// # Arguments
    ///
    /// * `tab_index` - Tab index parameter (`TabIndex`, passed as `TabIndex`).
    ///
    /// # Returns
    ///
    /// Updated `Dom` with `tab index` configured, allowing chained builder calls.
    #[inline]
    #[must_use]
    pub const fn with_tab_index(mut self, tab_index: TabIndex) -> Self {
        self.root.set_tab_index(tab_index);
        self
    }
    /// Marks this node as inline editable (`contenteditable`) and returns `self`.
    ///
    /// # Arguments
    ///
    /// * `contenteditable` - Boolean flag controlling `contenteditable` (`true` or `false`).
    ///
    /// # Returns
    ///
    /// Updated `Dom` with `contenteditable` configured, allowing chained builder calls.
    #[inline]
    #[must_use]
    pub const fn with_contenteditable(mut self, contenteditable: bool) -> Self {
        self.root.set_contenteditable(contenteditable);
        self
    }
    /// Attaches optional `RefAny` user data (`OptionRefAny`) to this DOM node and returns the updated `Dom`.
    ///
    /// # Arguments
    ///
    /// * `data` - Optional `OptionRefAny` specifying data (pass `None` to use the default or omit).
    ///
    /// # Returns
    ///
    /// Updated `Dom` with `dataset` configured, allowing chained builder calls.
    #[inline]
    #[must_use]
    pub fn with_dataset(mut self, data: OptionRefAny) -> Self {
        self.root.set_dataset(data);
        self
    }
    /// Setter form of `with_dataset`.
    ///
    /// # Arguments
    ///
    /// * `data` - Optional `OptionRefAny` specifying data (pass `None` to use the default or omit).
    #[inline]
    pub fn set_dataset(&mut self, data: OptionRefAny) {
        self.root.set_dataset(data);
    }
    /// Attaches an app-defined marker string to the root node, resolvable via `CallbackInfo::get_node_id_by_marker` (`None` clears it).
    ///
    /// # Arguments
    ///
    /// * `marker` - Optional `OptionString` specifying marker (pass `None` to use the default or omit).
    ///
    /// # Returns
    ///
    /// Updated `Dom` with `marker` configured, allowing chained builder calls.
    #[inline]
    #[must_use]
    pub fn with_marker(mut self, marker: OptionString) -> Self {
        self.root.set_marker(marker);
        self
    }
    /// Setter form of `with_marker`.
    ///
    /// # Arguments
    ///
    /// * `marker` - Optional `OptionString` specifying marker (pass `None` to use the default or omit).
    #[inline]
    pub fn set_marker(&mut self, marker: OptionString) {
        self.root.set_marker(marker);
    }
    /// Draws this node as part of its parent: it takes the parent's hover,
    /// press and focus (see `NodeData::set_part_of_parent`).
    ///
    /// # Arguments
    ///
    /// * `part` - Boolean flag controlling `part` (`true` or `false`).
    ///
    /// # Returns
    ///
    /// Updated `Dom` with `part of parent` configured, allowing chained builder calls.
    #[inline]
    #[must_use]
    pub fn with_part_of_parent(mut self, part: bool) -> Self {
        self.root.set_part_of_parent(part);
        self
    }
    /// Setter form of [`Self::with_part_of_parent`].
    #[inline]
    pub fn set_part_of_parent(&mut self, part: bool) {
        self.root.set_part_of_parent(part);
    }
    /// Setter form of [`Self::with_key`].
    #[inline]
    pub fn set_key<K: Hash>(&mut self, key: K) {
        self.root.set_key(key);
    }
    /// Setter form of `with_merge_callback`.
    ///
    /// # Arguments
    ///
    /// * `callback` - Callback of type `DatasetMergeCallback` invoked by `Dom::set_merge_callback` (`DatasetMergeCallback` callback wrapper).
    #[inline]
    pub fn set_merge_callback<C: Into<DatasetMergeCallback>>(&mut self, callback: C) {
        self.root.set_merge_callback(callback);
    }
    /// Setter form of `with_transient_content`.
    ///
    /// # Arguments
    ///
    /// * `data` - Caller-owned user state passed through to the callback via `RefAny` (for example `RefAny::new(MyState::default())`).
    /// * `callback` - Callback of type `TransientContentCallback` invoked by `Dom::set_transient_content` (`TransientContentCallback` callback wrapper).
    #[inline]
    pub fn set_transient_content<C: Into<TransientContentCallback>>(
        &mut self,
        data: RefAny,
        callback: C,
    ) {
        self.root.set_transient_content(data, callback);
    }
    /// Setter form of [`Self::with_svg_data`].
    #[inline]
    pub fn set_svg_data(&mut self, data: SvgNodeData) {
        self.root.set_svg_data(data);
    }
    /// Setter form of `with_attributes`.
    ///
    /// # Arguments
    ///
    /// * `attributes` - Attributes parameter (`AttributeTypeVec`, passed as `AttributeTypeVec`).
    #[inline]
    pub fn set_attributes(&mut self, attributes: AttributeTypeVec) {
        self.root.set_attributes(attributes);
    }

    /// Attaches a node-local animation callback named `name`, resolved by `-azul-animation-in` / `-azul-animation-out` after stylesheet `@keyframes`.
    ///
    /// # Arguments
    ///
    /// * `name` - Identifier or symbolic name string (for example `"main"`).
    /// * `callback` - Callback of type `ZombieAnimCallback` invoked by `Dom::with_animation_callback` (`ZombieAnimCallback` callback wrapper).
    /// * `data` - Caller-owned user state passed through to the callback via `RefAny` (for example `RefAny::new(MyState::default())`).
    ///
    /// # Returns
    ///
    /// Updated `Dom` with `animation callback` configured, allowing chained builder calls.
    #[must_use]
    pub fn with_animation_callback(
        mut self,
        name: AzString,
        callback: crate::resources::ZombieAnimCallback,
        data: RefAny,
    ) -> Self {
        self.root.add_animation_callback(name, callback, data);
        self
    }
    /// Replaces this node's HTML `id` and `class` selector attributes and returns the updated `Dom`.
    ///
    /// # Arguments
    ///
    /// * `ids_and_classes` - Ids and classes parameter (`IdOrClassVec`, passed as `IdOrClassVec`).
    ///
    /// # Returns
    ///
    /// Updated `Dom` with `ids and classes` configured, allowing chained builder calls.
    #[inline]
    #[must_use]
    pub fn with_ids_and_classes(mut self, ids_and_classes: IdOrClassVec) -> Self {
        self.root.set_ids_and_classes(ids_and_classes);
        self
    }

    /// Adds `attr` to this DOM element.
    ///
    /// # Arguments
    ///
    /// * `attr` - Attr parameter (`AttributeType`, passed as `AttributeType`).
    ///
    /// # Returns
    ///
    /// Updated `Dom` with `attribute` configured, allowing chained builder calls.
    #[inline]
    #[must_use]
    pub fn with_attribute(mut self, attr: AttributeType) -> Self {
        let mut attrs = self.root.attributes().clone();
        let mut v = attrs.into_library_owned_vec();
        v.push(attr);
        self.root.set_attributes(v.into());
        self
    }

    /// Adds multiple attributes to this DOM element.
    ///
    /// # Arguments
    ///
    /// * `attributes` - Attributes parameter (`AttributeTypeVec`, passed as `AttributeTypeVec`).
    ///
    /// # Returns
    ///
    /// Updated `Dom` with `attributes` configured, allowing chained builder calls.
    #[inline]
    #[must_use]
    pub fn with_attributes(mut self, attributes: AttributeTypeVec) -> Self {
        self.root.set_attributes(attributes);
        self
    }

    /// Replaces this node's event callback vector (`CoreCallbackDataVec`) and returns the updated `Dom`.
    ///
    /// # Arguments
    ///
    /// * `callbacks` - Callbacks parameter (`CoreCallbackDataVec`, `CoreCallbackDataVec` callback wrapper).
    ///
    /// # Returns
    ///
    /// Updated `Dom` with `callbacks` configured, allowing chained builder calls.
    #[inline]
    #[must_use]
    pub fn with_callbacks(mut self, callbacks: CoreCallbackDataVec) -> Self {
        self.root.callbacks = callbacks;
        self
    }
    /// Legacy: builder-form for the flat property+conditions list. Each entry
    /// becomes a single-declaration rule at `rule_priority::INLINE`.
    ///
    /// # Arguments
    ///
    /// * `css_props` - Css props parameter (`CssPropertyWithConditionsVec`, passed as `CssPropertyWithConditionsVec`).
    ///
    /// # Returns
    ///
    /// Updated `Dom` with `css props` configured, allowing chained builder calls.
    #[inline]
    #[must_use]
    pub fn with_css_props(mut self, css_props: CssPropertyWithConditionsVec) -> Self {
        self.root.style = css_props.into();
        self
    }
    /// Builder-form for setting the inline `Css` directly.
    #[inline]
    #[must_use]
    pub fn with_style(mut self, style: azul_css::css::Css) -> Self {
        self.root.style = style;
        self
    }

    /// Assigns a stable reconciliation key to the root node so its dataset, focus, and scroll state persist across list reorderings.
    ///
    /// # Arguments
    ///
    /// * `key` - Lookup or entry key string (for example `"theme"`).
    ///
    /// # Returns
    ///
    /// Updated `Dom` with `key` configured, allowing chained builder calls.
    #[inline]
    #[must_use]
    pub fn with_key<K: Hash>(mut self, key: K) -> Self {
        self.root.set_key(key);
        self
    }

    /// Associates a `version` number with a `VirtualView` node; rebuilds with matching callback and version reuse the existing view without re-invoking its callback.
    ///
    /// # Arguments
    ///
    /// * `version` - Version value as `u64` (for example `0` or `1`).
    ///
    /// # Returns
    ///
    /// Updated `Dom` with `virtual view version` configured, allowing chained builder calls.
    #[inline]
    #[must_use]
    pub fn with_virtual_view_version(mut self, version: u64) -> Self {
        self.root.set_virtual_view_version(version);
        self
    }

    /// Setter form of `with_virtual_view_version`.
    ///
    /// # Arguments
    ///
    /// * `version` - Version value as `u64` (for example `0` or `1`).
    #[inline]
    pub fn set_virtual_view_version(&mut self, version: u64) {
        self.root.set_virtual_view_version(version);
    }

    /// Registers `callback` to transfer heavy dataset state (such as decoders or connections) from the previous frame's matching node during reconciliation.
    ///
    /// # Arguments
    ///
    /// * `callback` - Callback of type `DatasetMergeCallback` invoked by `Dom::with_merge_callback` (`DatasetMergeCallback` callback wrapper).
    ///
    /// # Returns
    ///
    /// Updated `Dom` with `merge callback` configured, allowing chained builder calls.
    #[inline]
    #[must_use]
    pub fn with_merge_callback<C: Into<DatasetMergeCallback>>(mut self, callback: C) -> Self {
        self.root.set_merge_callback(callback);
        self
    }

    /// Registers a lazy content builder for `<transient-window>`, invoked only when the popup or window becomes visible.
    ///
    /// # Arguments
    ///
    /// * `data` - Caller-owned user state passed through to the callback via `RefAny` (for example `RefAny::new(MyState::default())`).
    /// * `callback` - Callback of type `TransientContentCallback` invoked by `Dom::with_transient_content` (`TransientContentCallback` callback wrapper).
    ///
    /// # Returns
    ///
    /// Updated `Dom` with `transient content` configured, allowing chained builder calls.
    #[inline]
    #[must_use]
    pub fn with_transient_content<C: Into<TransientContentCallback>>(
        mut self,
        data: RefAny,
        callback: C,
    ) -> Self {
        self.root.set_transient_content(data, callback);
        self
    }

    /// Parses and applies inline CSS declarations, pseudo-selectors, and nested `@`-rules on this node.
    ///
    /// # Arguments
    ///
    /// * `style` - Style string (for example `"Hello"`).
    #[cfg(feature = "css_parser")]
    pub fn set_css(&mut self, style: &str) {
        // Unified, `@scope`-like model: a CSS string parses into a `Css` struct that is
        // pushed onto THIS Dom subtree's `.css` vec, where the cascade selector-matches
        // it against the subtree (`collect_css_from_dom` → `CssPropertyCache::restyle`).
        // `with_css` is the single CSS entry point — there is no separate node-only inline
        // path, and the old `with_component_css` is folded into this. A bare-declaration
        // string (`color: red`) parses to `* { color: red }` and so applies to the whole
        // subtree, exactly like attaching a `@scope { :scope { ... } }` block.
        // `parse_scoped`, not `parse_inline`: this sheet is selector-matched, so a
        // `:hover { .. }` block stays the selector `*:hover` (a node's OWN style
        // turns it into a condition instead).
        self.add_component_css(azul_css::css::Css::parse_scoped(style));
    }

    /// Builder method for `set_css`
    ///
    /// # Arguments
    ///
    /// * `style` - Style string (for example `"Hello"`).
    ///
    /// # Returns
    ///
    /// Updated `Dom` with `css` configured, allowing chained builder calls.
    #[must_use]
    #[cfg(feature = "css_parser")]
    pub fn with_css(mut self, style: &str) -> Self {
        self.set_css(style);
        self
    }

    /// Sets the context menu for the root node
    ///
    /// # Arguments
    ///
    /// * `context_menu` - Context menu parameter (`Menu`, passed as `Menu`).
    #[inline]
    pub fn set_context_menu(&mut self, context_menu: Menu) {
        self.root.set_context_menu(context_menu);
    }

    /// Attaches a popup context menu triggered by right-clicking this node and returns `self`.
    ///
    /// # Arguments
    ///
    /// * `context_menu` - Context menu parameter (`Menu`, passed as `Menu`).
    ///
    /// # Returns
    ///
    /// Updated `Dom` with `context menu` configured, allowing chained builder calls.
    #[inline]
    #[must_use]
    pub fn with_context_menu(mut self, context_menu: Menu) -> Self {
        self.set_context_menu(context_menu);
        self
    }

    /// Sets the menu bar for the root node
    ///
    /// # Arguments
    ///
    /// * `menu_bar` - Menu bar parameter (`Menu`, passed as `Menu`).
    #[inline]
    pub fn set_menu_bar(&mut self, menu_bar: Menu) {
        self.root.set_menu_bar(menu_bar);
    }

    /// Attaches a window menu bar definition to this DOM node and returns `self`.
    ///
    /// # Arguments
    ///
    /// * `menu_bar` - Menu bar parameter (`Menu`, passed as `Menu`).
    ///
    /// # Returns
    ///
    /// Updated `Dom` with `menu bar` configured, allowing chained builder calls.
    #[inline]
    #[must_use]
    pub fn with_menu_bar(mut self, menu_bar: Menu) -> Self {
        self.set_menu_bar(menu_bar);
        self
    }

    /// Attaches an alpha `ImageMask` clipping mask to this DOM node and returns `self`.
    ///
    /// # Arguments
    ///
    /// * `clip_mask` - Clip mask parameter (`ImageMask`, passed as `ImageMask`).
    ///
    /// # Returns
    ///
    /// Updated `Dom` with `clip mask` configured, allowing chained builder calls.
    #[inline]
    #[must_use]
    pub fn with_clip_mask(mut self, clip_mask: ImageMask) -> Self {
        self.root.set_clip_mask(clip_mask);
        self
    }

    #[inline]
    #[must_use]
    pub fn with_svg_clip_path(mut self, clip: crate::svg::SvgMultiPolygon) -> Self {
        self.root.set_svg_data(SvgNodeData::Path(clip));
        self
    }

    #[inline]
    #[must_use]
    pub fn with_svg_data(mut self, data: SvgNodeData) -> Self {
        self.root.set_svg_data(data);
        self
    }

    #[inline]
    /// Sets this node's accessible name while keeping its existing role, value, and state fields.
    ///
    /// # Arguments
    ///
    /// * `name` - Identifier or symbolic name string (for example `"main"`).
    ///
    /// # Returns
    ///
    /// Updated `Dom` with `accessibility name` configured, allowing chained builder calls.
    #[must_use]
    pub fn with_accessibility_name<S: Into<AzString>>(self, name: S) -> Self {
        self.with_accessibility_assign(AccessibilityInfo {
            accessibility_name: Some(name.into()).into(),
            ..AccessibilityInfo::default()
        })
    }

    /// Merges specified fields from `patch` into this node's `AccessibilityInfo` while preserving unspecified fields (see `AccessibilityInfo::assign`).
    ///
    /// # Arguments
    ///
    /// * `patch` - Patch parameter (`AccessibilityInfo`, passed as `AccessibilityInfo`).
    ///
    /// # Returns
    ///
    /// Updated `Dom` with `accessibility assign` configured, allowing chained builder calls.
    #[must_use]
    pub fn with_accessibility_assign(mut self, patch: AccessibilityInfo) -> Self {
        let info = self
            .root
            .accessibility
            .as_ref()
            .map_or_else(AccessibilityInfo::default, |b| (**b).clone());
        self.root.set_accessibility_info(info.assigned(patch));
        self
    }

    /// Links this node's accessible label to an existing DOM node (`label`) while keeping its other accessibility fields.
    ///
    /// # Arguments
    ///
    /// * `label` - Labelling DOM node (`DomNodeId`) referenced for accessibility (for example `DomNodeId::from_dom_node(DomId::ROOT_ID, label_node)`).
    ///
    /// # Returns
    ///
    /// Updated `Dom` with `accessibility labelled by` configured, allowing chained builder calls.
    #[must_use]
    pub fn with_accessibility_labelled_by(self, label: DomNodeId) -> Self {
        self.with_accessibility_assign(AccessibilityInfo {
            labelled_by: Some(label).into(),
            ..AccessibilityInfo::default()
        })
    }

    /// Attaches ARIA/accessibility metadata (`AccessibilityInfo`) to this DOM node and returns `self`.
    ///
    /// # Arguments
    ///
    /// * `accessibility_info` - Accessibility info parameter (`AccessibilityInfo`, passed as `AccessibilityInfo`).
    ///
    /// # Returns
    ///
    /// Updated `Dom` with `accessibility info` configured, allowing chained builder calls.
    #[must_use]
    pub fn with_accessibility_info(mut self, accessibility_info: AccessibilityInfo) -> Self {
        self.root.set_accessibility_info(accessibility_info);
        self
    }

    /// Expands flat builder storage recursively and recomputes `estimated_total_children` across the subtree.
    ///
    /// # Returns
    ///
    /// Computed `usize` result (for example `0` or `1`).
    pub fn fixup_children_estimated(&mut self) -> usize {
        // Every way to a `StyledDom` starts here, at every node: a `Dom` that
        // carries its tree flat is its tree from here on.
        self.expand_flat();
        if self.children.is_empty() {
            self.estimated_total_children = 0;
        } else {
            self.estimated_total_children = self
                .children
                .iter_mut()
                .map(|s| s.fixup_children_estimated() + 1)
                .sum();
        }
        self.estimated_total_children
    }
}

impl core::iter::FromIterator<Self> for Dom {
    fn from_iter<I: IntoIterator<Item = Self>>(iter: I) -> Self {
        let mut estimated_total_children = 0;
        let children = iter
            .into_iter()
            .map(|mut c| {
                // As in `add_child`: a flat child becomes its tree.
                c.expand_flat();
                c
            })
            .inspect(|c| {
                estimated_total_children += c.estimated_total_children + 1;
            })
            .collect::<Vec<Self>>();

        Self {
            root: NodeData::create_div(),
            children: children.into(),
            css: azul_css::css::CssVec::from_const_slice(&[]),
            estimated_total_children,
        }
    }
}

impl fmt::Debug for Dom {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        fn print_dom(d: &Dom, f: &mut fmt::Formatter<'_>) -> fmt::Result {
            write!(f, "Dom {{\r\n")?;
            write!(f, "\troot: {:#?}\r\n", d.root)?;
            write!(
                f,
                "\testimated_total_children: {:#?}\r\n",
                d.estimated_total_children
            )?;
            write!(f, "\tchildren: [\r\n")?;
            for c in &d.children {
                print_dom(c, f)?;
            }
            write!(f, "\t]\r\n")?;
            write!(f, "}}\r\n")?;
            Ok(())
        }

        print_dom(self, f)
    }
}

/// The builder of the flat form: a child module, so it reads a node's rarely
/// used fields where they are.
#[path = "dom_builder.rs"]
pub mod builder;
#[cfg(feature = "std")]
pub use self::builder::set_flat_widgets_on_this_thread;
pub use self::builder::{
    fingerprint_built_dom, fingerprint_built_dom_against, flat_expansions_on_this_thread,
    flat_widgets_enabled, DomBuilder, FlatDom,
};

#[cfg(test)]
#[path = "dom_test.rs"]
mod dom_test;
