//! The arithmetic of `assert_layout`: one property of a node's box compared with a number, with a size that follows the window, the parent
//! or the node's own text size, and the place of the node compared with the place of another.
//!
//! ```json
//! { "op": "assert_layout", "selector": "#list",    "property": "width",  "expected": 180 }
//! { "op": "assert_layout", "selector": "#list",    "property": "width",  "max": { "of": "window", "property": "width", "scale": 0.5 } }
//! { "op": "assert_layout", "selector": "#card",    "property": "right",  "max": { "of": "parent", "property": "right" } }
//! { "op": "assert_layout", "selector": "#row",     "property": "height", "min": { "em": 2.5 } }
//! { "op": "assert_layout", "selector": "#preview", "below": "#list" }
//! { "op": "assert_layout", "selector": ".icon",    "within": ".pill", "property": "center_x", "expected": 0 }
//! ```
//!
//! A page for phones is not 411 px wide in the tests of its layout: the window is any width, the text any size, and what holds is a
//! relation. The properties are `x`, `y`, `width`, `height`, the two far edges `right` (`x + width`) and `bottom` (`y + height`) and the
//! middle `center_x` and `center_y`, in logical px of the window. With `within`, the selector of a container, the properties of the node
//! that are places count from the container: `x`, `y`, `right` and `bottom` from its top left corner, `center_x` and `center_y` from its
//! middle, so that `0` says the node is centred in it whatever the page around them does. The value a property is compared with is one of
//!
//! * a number: px;
//! * `{ "em": n }`: `n` times the font size of the node (the size it is drawn at, the system's text size included), so a row that must
//!   grow with its text is asserted at every text size by one number;
//! * `{ "of": "window" | "parent", "property": ..., "scale": n }`: `n` (default 1) times that property of the window (`x` and `y` are 0)
//!   or of the node's parent.
//!
//! `expected` is the value within `tolerance` (default 0.5 px), `min` and `max` the least and the most the property may be, `tolerance` more
//! or less. `below`, `above`, `left_of` and `right_of` name another node by a selector: the node lies wholly under, over, left of or right of
//! it, `tolerance` more or less. Every given constraint must hold, so one step can say "at most half the window and under the list".
//!
//! The step is read by [`Ask::read`] before any node is looked at, and every constraint it cannot make sense of is refused: a typo'd bound
//! that is dropped would assert nothing while the step reports green.

use serde_json::{Map, Value};

use super::AssertionResult;

/// What `tolerance` is when the step gives none.
const DEFAULT_TOLERANCE: f64 = 0.5;

/// The value of `key` in the params of a step, `None` when it is not there or `null` (a step may spell an absent bound as `null`).
fn given<'a>(params: &'a Value, key: &str) -> Option<&'a Value> {
    params.get(key).filter(|value| !value.is_null())
}

/// The properties of a box a step can name.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Property {
    X,
    Y,
    Width,
    Height,
    Right,
    Bottom,
    CenterX,
    CenterY,
}

impl Property {
    /// The names, for the answer to one that is none.
    const NAMES: &'static str = "x, y, width, height, right, bottom, center_x, center_y";

    fn parse(name: &str) -> Result<Self, String> {
        match name {
            "x" => Ok(Self::X),
            "y" => Ok(Self::Y),
            "width" => Ok(Self::Width),
            "height" => Ok(Self::Height),
            "right" => Ok(Self::Right),
            "bottom" => Ok(Self::Bottom),
            "center_x" => Ok(Self::CenterX),
            "center_y" => Ok(Self::CenterY),
            other => Err(format!("unknown property '{other}' (use {})", Self::NAMES)),
        }
    }

    const fn name(self) -> &'static str {
        match self {
            Self::X => "x",
            Self::Y => "y",
            Self::Width => "width",
            Self::Height => "height",
            Self::Right => "right",
            Self::Bottom => "bottom",
            Self::CenterX => "center_x",
            Self::CenterY => "center_y",
        }
    }
}

/// The box of a node in window coordinates, in logical px.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct Bounds {
    pub(super) x: f64,
    pub(super) y: f64,
    pub(super) width: f64,
    pub(super) height: f64,
}

impl Bounds {
    const fn right(&self) -> f64 {
        self.x + self.width
    }

    const fn bottom(&self) -> f64 {
        self.y + self.height
    }

    const fn get(&self, property: Property) -> f64 {
        match property {
            Property::X => self.x,
            Property::Y => self.y,
            Property::Width => self.width,
            Property::Height => self.height,
            Property::Right => self.right(),
            Property::Bottom => self.bottom(),
            Property::CenterX => self.x + self.width / 2.0,
            Property::CenterY => self.y + self.height / 2.0,
        }
    }
}

/// What a step's values are measured against, as the layout of the window has it now.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct Around {
    /// The node the step is about.
    pub(super) subject: Bounds,
    /// Its parent, `None` for a node that has none.
    pub(super) parent: Option<Bounds>,
    /// The window: `x` and `y` are 0.
    pub(super) window: Bounds,
    /// The font size the node is drawn at, in px.
    pub(super) font_px: f64,
    /// The container the step names with `within`: the places of the node count from it.
    pub(super) within: Option<Bounds>,
}

impl Around {
    /// The value of `property` for the node: its own, or, in a container, the distance from the container (the corner for `x`, `y`,
    /// `right` and `bottom`, the middle for `center_x` and `center_y`; the sizes are the node's either way).
    fn measured(&self, property: Property) -> f64 {
        let own = self.subject.get(property);
        let Some(container) = self.within else { return own };
        match property {
            Property::X | Property::Right => own - container.x,
            Property::Y | Property::Bottom => own - container.y,
            Property::CenterX | Property::CenterY => own - container.get(property),
            Property::Width | Property::Height => own,
        }
    }
}

/// What an `of` value measures against.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Of {
    Window,
    Parent,
}

/// A value of a step: what a property is compared with.
#[derive(Clone, Debug, PartialEq)]
enum Operand {
    /// A number of px.
    Px(f64),
    /// A multiple of the font size of the node.
    Em(f64),
    /// A multiple of a property of the window or of the parent.
    Of { of: Of, property: Property, scale: f64 },
}

impl Operand {
    /// The value `key` of a step has, or why it is none.
    fn read(key: &str, value: &Value) -> Result<Self, String> {
        match value {
            Value::Number(number) => number
                .as_f64()
                .map(Self::Px)
                .ok_or_else(|| format!("assert_layout: '{key}' is no number: {value}")),
            Value::Object(fields) => Self::read_fields(key, fields),
            other => Err(format!(
                "assert_layout: '{key}' must be a number, {{\"em\": n}} or {{\"of\": \"window\" | \"parent\", \"property\": ..., \"scale\": n}}, not {other}"
            )),
        }
    }

    fn read_fields(key: &str, fields: &Map<String, Value>) -> Result<Self, String> {
        let known: &[&str] = if fields.contains_key("em") { &["em"] } else { &["of", "property", "scale"] };
        if let Some(extra) = fields.keys().find(|field| !known.contains(&field.as_str())) {
            return Err(format!(
                "assert_layout: '{key}' has no field '{extra}' (known: {})",
                known.join(", ")
            ));
        }
        if let Some(em) = fields.get("em") {
            let times = em
                .as_f64()
                .ok_or_else(|| format!("assert_layout: '{key}': \"em\" must be a number, not {em}"))?;
            return Ok(Self::Em(times));
        }
        let of = match fields.get("of").and_then(Value::as_str) {
            Some("window") => Of::Window,
            Some("parent") => Of::Parent,
            _ => {
                return Err(format!(
                    "assert_layout: '{key}' needs \"of\": \"window\" or \"parent\" (or it is a number, or {{\"em\": n}})"
                ))
            }
        };
        let Some(property) = fields.get("property").and_then(Value::as_str) else {
            return Err(format!(
                "assert_layout: '{key}' needs a \"property\" to measure (use {})",
                Property::NAMES
            ));
        };
        let property = Property::parse(property).map_err(|why| format!("assert_layout: '{key}': {why}"))?;
        let scale = match fields.get("scale") {
            None => 1.0,
            Some(scale) => scale
                .as_f64()
                .ok_or_else(|| format!("assert_layout: '{key}': \"scale\" must be a number, not {scale}"))?,
        };
        Ok(Self::Of { of, property, scale })
    }

    /// `(the px the value stands for, how it came about)`; the second is empty for a plain number.
    fn resolve(&self, around: &Around) -> Result<(f64, String), String> {
        match *self {
            Self::Px(px) => Ok((px, String::new())),
            Self::Em(times) => Ok((
                times * around.font_px,
                format!("{times}em at a font size of {:.1}", around.font_px),
            )),
            Self::Of { of, property, scale } => {
                let (measured, name) = match of {
                    Of::Window => (around.window, "window"),
                    Of::Parent => match around.parent {
                        Some(parent) => (parent, "parent"),
                        None => return Err("the node has no parent to measure against".to_string()),
                    },
                };
                let base = measured.get(property);
                Ok((
                    base * scale,
                    format!("{scale} x the {name}'s {} ({base:.1})", property.name()),
                ))
            }
        }
    }
}

/// How a property is compared with a value.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Kind {
    Equals,
    AtLeast,
    AtMost,
}

/// One of `expected`, `min` and `max` of a step.
#[derive(Clone, Debug, PartialEq)]
struct Comparison {
    /// The key of the step it came from, for the answers.
    key: &'static str,
    kind: Kind,
    operand: Operand,
}

/// On which side of another node a node must lie.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Direction {
    Below,
    Above,
    LeftOf,
    RightOf,
}

/// What a step asks of a node: the comparisons of one property and the places relative to other nodes.
#[derive(Clone, Debug, PartialEq)]
pub(super) struct Ask {
    property: Option<Property>,
    comparisons: Vec<Comparison>,
    /// The nodes (by selector) the node must lie beside, in the order the step gave them.
    relations: Vec<(Direction, String)>,
    /// The selector of the container the places of the node count from, if the step names one.
    within: Option<String>,
    tolerance: f64,
}

impl Ask {
    /// What the params of an `assert_layout` step ask, or why they ask nothing a step can check (`selector` is the caller's).
    pub(super) fn read(params: &Value) -> Result<Self, String> {
        let property = match given(params, "property") {
            None => None,
            Some(Value::String(name)) => Some(Property::parse(name).map_err(|why| format!("assert_layout: {why}"))?),
            Some(other) => {
                return Err(format!(
                    "assert_layout: 'property' must be a text ({}), not {other}",
                    Property::NAMES
                ))
            }
        };
        let mut comparisons = Vec::new();
        for (key, kind) in [("expected", Kind::Equals), ("min", Kind::AtLeast), ("max", Kind::AtMost)] {
            if let Some(value) = given(params, key) {
                comparisons.push(Comparison { key, kind, operand: Operand::read(key, value)? });
            }
        }
        match (property.is_some(), comparisons.is_empty()) {
            (true, true) => {
                return Err("assert_layout: 'property' needs an 'expected', a 'min' or a 'max' to compare with".to_string())
            }
            (false, false) => {
                return Err(format!(
                    "assert_layout: 'expected', 'min' and 'max' need a 'property' ({})",
                    Property::NAMES
                ))
            }
            _ => {}
        }
        let mut relations = Vec::new();
        for (key, direction) in [
            ("below", Direction::Below),
            ("above", Direction::Above),
            ("left_of", Direction::LeftOf),
            ("right_of", Direction::RightOf),
        ] {
            match given(params, key) {
                None => {}
                Some(Value::String(selector)) if !selector.is_empty() => relations.push((direction, selector.clone())),
                Some(other) => {
                    return Err(format!("assert_layout: '{key}' must be the selector of another node, not {other}"))
                }
            }
        }
        if property.is_none() && relations.is_empty() {
            return Err("assert_layout: nothing to assert: give a 'property' with an 'expected', 'min' or 'max', or one of 'below', 'above', \
                        'left_of', 'right_of'"
                .to_string());
        }
        // an empty selector names no container
        let within = match given(params, "within") {
            None => None,
            Some(Value::String(selector)) => Some(selector.clone()).filter(|selector| !selector.is_empty()),
            Some(other) => {
                return Err(format!("assert_layout: 'within' must be the selector of a container, not {other}"))
            }
        };
        let tolerance = match given(params, "tolerance") {
            None => DEFAULT_TOLERANCE,
            Some(value) => value.as_f64().filter(|px| *px >= 0.0).ok_or_else(|| {
                format!("assert_layout: 'tolerance' must be a number of px, 0 or more, not {value}")
            })?,
        };
        Ok(Self { property, comparisons, relations, within, tolerance })
    }

    /// The selector of the container the step measures the node's places from.
    pub(super) fn container(&self) -> Option<&str> {
        self.within.as_deref()
    }

    /// The nodes the step wants its node placed against, with the side, in the order of the step.
    pub(super) fn relations(&self) -> &[(Direction, String)] {
        &self.relations
    }

    /// Judge `who` (the selector of the node) against what the layout says: `others[i]` is the box of the node of `relations()[i]`.
    pub(super) fn judge(&self, who: &str, around: &Around, others: &[Bounds]) -> AssertionResult {
        let label = self
            .within
            .as_ref()
            .map_or_else(|| format!("'{who}'"), |container| format!("'{who}' within '{container}'"));
        let mut held = Vec::new();
        if let Some(property) = self.property {
            for comparison in &self.comparisons {
                match self.compare(&label, property, comparison, around) {
                    Ok(said) => held.push(said),
                    Err(failed) => return failed,
                }
            }
        }
        for ((direction, selector), other) in self.relations.iter().zip(others) {
            match self.relate(&label, *direction, selector, &around.subject, other) {
                Ok(said) => held.push(said),
                Err(failed) => return failed,
            }
        }
        AssertionResult::pass(format!("assert_layout: {label} {}", held.join("; ")))
    }

    /// One comparison: what holds (the part of the answer after the node's `label`), or the failed assertion.
    fn compare(
        &self,
        label: &str,
        property: Property,
        comparison: &Comparison,
        around: &Around,
    ) -> Result<String, AssertionResult> {
        let name = property.name();
        let actual = around.measured(property);
        let (value, how) = comparison
            .operand
            .resolve(around)
            .map_err(|why| AssertionResult::fail(format!("assert_layout: {label} {}: {why}", comparison.key)))?;
        let tolerance = self.tolerance;
        let with_how = if how.is_empty() { String::new() } else { format!("; {how}") };
        match comparison.kind {
            Kind::Equals if (actual - value).abs() <= tolerance => {
                Ok(format!("{name} = {actual:.1} (expected {value:.1} ± {tolerance:.1}{with_how})"))
            }
            Kind::Equals => Err(AssertionResult::fail_with(
                format!("assert_layout: {label} {name} mismatch"),
                format!("{value:.1} (± {tolerance:.1}{with_how})"),
                format!("{actual:.1}"),
            )),
            Kind::AtLeast if actual >= value - tolerance => {
                Ok(format!("{name} = {actual:.1} (at least {value:.1}, tolerance {tolerance:.1}{with_how})"))
            }
            Kind::AtLeast => Err(AssertionResult::fail_with(
                format!("assert_layout: {label} {name} is under its 'min'"),
                format!("at least {value:.1} (tolerance {tolerance:.1}{with_how})"),
                format!("{actual:.1}"),
            )),
            Kind::AtMost if actual <= value + tolerance => {
                Ok(format!("{name} = {actual:.1} (at most {value:.1}, tolerance {tolerance:.1}{with_how})"))
            }
            Kind::AtMost => Err(AssertionResult::fail_with(
                format!("assert_layout: {label} {name} is over its 'max'"),
                format!("at most {value:.1} (tolerance {tolerance:.1}{with_how})"),
                format!("{actual:.1}"),
            )),
        }
    }

    /// One relation: the node lies wholly on `direction`'s side of `other`, `tolerance` more or less.
    fn relate(
        &self,
        label: &str,
        direction: Direction,
        selector: &str,
        subject: &Bounds,
        other: &Bounds,
    ) -> Result<String, AssertionResult> {
        // (the words, the edge of the node, its value, the edge of the other node, its value, the node must be at least that far (else at most))
        let (words, edge, actual, other_edge, limit, at_least) = match direction {
            Direction::Below => ("below", "y", subject.y, "bottom", other.bottom(), true),
            Direction::Above => ("above", "bottom", subject.bottom(), "y", other.y, false),
            Direction::LeftOf => ("left of", "right", subject.right(), "x", other.x, false),
            Direction::RightOf => ("right of", "x", subject.x, "right", other.right(), true),
        };
        let tolerance = self.tolerance;
        let holds = if at_least { actual >= limit - tolerance } else { actual <= limit + tolerance };
        if holds {
            Ok(format!("is {words} '{selector}' ({edge} {actual:.1}, the {other_edge} of '{selector}' {limit:.1})"))
        } else {
            let sign = if at_least { ">=" } else { "<=" };
            Err(AssertionResult::fail_with(
                format!("assert_layout: {label} is not {words} '{selector}'"),
                format!("{edge} {sign} {limit:.1} (the {other_edge} of '{selector}', tolerance {tolerance:.1})"),
                format!("{edge} = {actual:.1}"),
            ))
        }
    }
}
