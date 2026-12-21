//! The sizes of the controls of a desktop window: three steps, one height, one text size, one radius each.
//!
//! A push button, a text field, a drop-down, a segment and a page number that stand in one row are the same
//! [`ControlStep`], so they are as tall as each other and their words are one size. The height is a floor
//! (`min-height` of the border box, the words centred in it): a control grows with the system's text size and
//! never cuts its label. On a phone [`super::decl::touch_target_floor`] comes after it and wins: 48 dp on
//! Android, 44 pt on iOS, with the label at [`TOUCH_FONT_PX`].

use azul_css::{
    dynamic_selector::{CssPropertyWithConditions, DynamicSelector, OsCondition},
    props::{
        basic::StyleFontSize,
        layout::{LayoutBoxSizing, LayoutMinHeight, LayoutMinWidth},
        property::CssProperty,
    },
};

use super::decl;

/// One step of the desktop's control sizes, in px.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct ControlStep {
    /// The height of the whole control, its border included.
    pub height: isize,
    /// The room over and under the words: small, so that `height` sets the height of a control and not the line
    /// height of the font it is set in.
    pub pad_y: isize,
    /// The room left and right of a button's words.
    pub pad_x: isize,
    /// The room left and right of a field's value.
    pub field_pad_x: isize,
    /// The text size.
    pub font: isize,
    /// The size of an icon in the control.
    pub icon: isize,
    /// The corner radius.
    pub radius: isize,
}

/// The border of a control.
pub(crate) const BORDER: isize = 1;

/// A control inside another one: a chip, a key of a bar.
pub(crate) const SMALL: ControlStep =
    ControlStep { height: 20, pad_y: 0, pad_x: 8, field_pad_x: 5, font: 12, icon: 14, radius: 4 };

/// Every control that says nothing else.
pub(crate) const NORMAL: ControlStep =
    ControlStep { height: 24, pad_y: 2, pad_x: 12, field_pad_x: 6, font: 13, icon: 16, radius: 4 };

/// The one command a page is about (`ButtonType::Illuminated`).
pub(crate) const PROMINENT: ControlStep =
    ControlStep { height: 32, pad_y: 3, pad_x: 16, field_pad_x: 8, font: 14, icon: 18, radius: 4 };

/// The text size of a button's label on Android and iOS, where the control is a finger tall.
pub(crate) const TOUCH_FONT_PX: isize = 14;

impl ControlStep {
    /// The room left and right of an icon that stands alone: a control 2 px wider than it is tall.
    #[must_use]
    pub(crate) const fn icon_pad_x(self) -> isize {
        (self.height - self.icon) / 2
    }

    /// The height of the step, as a floor of the border box.
    #[must_use]
    pub(crate) const fn floor(self) -> [CssPropertyWithConditions; 2] {
        [
            CssPropertyWithConditions::simple(CssProperty::const_box_sizing(LayoutBoxSizing::BorderBox)),
            CssPropertyWithConditions::simple(CssProperty::const_min_height(LayoutMinHeight::const_px(
                self.height,
            ))),
        ]
    }

    /// At least as wide as tall: a page number, an icon.
    #[must_use]
    pub(crate) const fn square_floor(self) -> CssPropertyWithConditions {
        CssPropertyWithConditions::simple(CssProperty::const_min_width(LayoutMinWidth::const_px(self.height)))
    }

    /// The padding of a button that shows an icon alone.
    #[must_use]
    pub(crate) const fn icon_padding(self) -> [CssPropertyWithConditions; 4] {
        decl::padding(self.pad_y, self.icon_pad_x(), self.pad_y, self.icon_pad_x())
    }

    /// The padding of a button with words.
    #[must_use]
    pub(crate) const fn button_padding(self) -> [CssPropertyWithConditions; 4] {
        decl::padding(self.pad_y, self.pad_x, self.pad_y, self.pad_x)
    }

    /// The padding of a field.
    #[must_use]
    pub(crate) const fn field_padding(self) -> [CssPropertyWithConditions; 4] {
        decl::padding(self.pad_y, self.field_pad_x, self.pad_y, self.field_pad_x)
    }

    /// The text size of a button's label: the step's, and [`TOUCH_FONT_PX`] on a phone.
    #[must_use]
    pub(crate) fn label_font(self) -> [CssPropertyWithConditions; 3] {
        let touch = |os| {
            CssPropertyWithConditions::with_condition(
                CssProperty::const_font_size(StyleFontSize::const_px(TOUCH_FONT_PX)),
                DynamicSelector::Os(os),
            )
        };
        [decl::font_size(self.font), touch(OsCondition::Android), touch(OsCondition::IOS)]
    }
}

#[cfg(test)]
#[path = "control_size_test.rs"]
mod control_size_test;
