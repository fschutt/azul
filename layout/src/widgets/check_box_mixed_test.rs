//! A check box can be mixed: neither checked nor unchecked, as the box of a group is when some of its members are
//! checked. It is drawn as a dash, a screen reader hears "mixed", and a click checks it.

use azul_core::{
    a11y::{AccessibilityRole, AccessibilityState},
    dom::{DomId, DomNodeId, NodeId},
    events::{EventFilter, HoverEventFilter},
    styled_dom::{NodeHierarchyItemId, StyledDom},
};
use azul_css::props::style::effects::StyleOpacity;

use super::*;
use crate::{callbacks::CallbackChange, widgets::roving::test_support as rv};

fn node(idx: usize) -> DomNodeId {
    DomNodeId {
        dom: DomId::ROOT_ID,
        node: NodeHierarchyItemId::from_crate_internal(Some(NodeId::new(idx))),
    }
}

/// The last opacity a node of the DOM declares, the one that wins.
fn opacity_of(node: &Dom) -> Option<f32> {
    crate::widgets::themes::theme_blocks::checks::live_inline(node).iter().rev().find_map(|(p, _)| match p {
        CssProperty::Opacity(o) => o.get_property().map(|o| o.inner.normalized()),
        _ => None,
    })
}

/// The opacities the click set, by node.
fn opacities(changes: &[CallbackChange]) -> Vec<(usize, f32)> {
    changes
        .iter()
        .filter_map(|c| match c {
            CallbackChange::ChangeNodeCssProperties { node_id, properties, .. } => {
                let o = properties.as_ref().iter().find_map(|p| match p {
                    CssProperty::Opacity(o) => o.get_property().map(|o: &StyleOpacity| o.inner.normalized()),
                    _ => None,
                })?;
                Some((node_id.index(), o))
            }
            _ => None,
        })
        .collect()
}

#[test]
fn a_mixed_box_says_mixed_in_every_theme() {
    for theme in [UiTheme::Flat, UiTheme::Flora] {
        for checked in [false, true] {
            let dom = CheckBox::create(checked).with_mixed(true).with_theme(theme).with_accessibility_name("All").dom();
            let info = dom.root.get_accessibility_info().expect("declared");
            assert_eq!(info.role, AccessibilityRole::CheckButton);
            assert_eq!(
                info.states.as_ref(),
                &[AccessibilityState::CheckedMixed],
                "{theme:?} checked={checked}: mixed wins over the flag"
            );
        }
    }
}

#[test]
fn a_box_that_is_not_mixed_is_as_it_always_was() {
    for theme in [UiTheme::Flat, UiTheme::Flora] {
        for checked in [false, true] {
            let dom = CheckBox::create(checked).with_theme(theme).dom();
            assert_eq!(dom.children.as_ref().len(), 1, "{theme:?}: the mark and nothing else");
            let want = if checked { AccessibilityState::CheckedTrue } else { AccessibilityState::CheckedFalse };
            assert_eq!(dom.root.get_accessibility_info().expect("declared").states.as_ref(), &[want]);
        }
    }
}

#[test]
fn a_mixed_box_holds_a_dash_after_its_hidden_mark() {
    for theme in [UiTheme::Flat, UiTheme::Flora] {
        let dom = CheckBox::create(true).with_mixed(true).with_theme(theme).dom();
        let kids = dom.children.as_ref();
        assert_eq!(kids.len(), 2, "{theme:?}: the mark and the dash");
        assert!(kids[0].root.has_class(CHECKBOX_CONTENT_CLASS_NAME), "{theme:?}: the mark first, as the click expects");
        assert!(kids[1].root.has_class("__azul-native-checkbox-mixed"), "{theme:?}: the dash second");
        // the mark is hidden: the dash says the state
        let hidden = opacity_of(&kids[0]) == Some(0.0);
        assert!(hidden, "{theme:?}: a mixed box shows its dash, not its mark");
    }
}

/// The changes a click on a box of `theme` that is `checked` and `mixed` pushes.
fn click(theme: UiTheme, checked: bool, mixed: bool) -> Vec<CallbackChange> {
    let dom = CheckBox::create(checked).with_mixed(mixed).with_theme(theme).dom();
    let styled = StyledDom::create_from_dom(dom);
    let (_, changes) =
        rv::fire(&styled, node(0), EventFilter::Hover(HoverEventFilter::Click)).expect("the box hears a click");
    changes
}

#[test]
fn a_click_on_a_mixed_box_checks_it_and_takes_the_dash_away() {
    for theme in [UiTheme::Flat, UiTheme::Flora] {
        for checked in [false, true] {
            let changes = click(theme, checked, true);
            let said = rv::announced_states(&changes);
            assert_eq!(said.len(), 1, "{theme:?}");
            assert_eq!(said[0].1, vec![AccessibilityState::CheckedTrue], "{theme:?} checked={checked}");
            let o = opacities(&changes);
            // the mark (node 1) is shown, the dash (node 2 in flat; node 3 in flora, behind the tick) is hidden
            assert!(o.contains(&(1, 1.0)), "{theme:?}: the mark shows: {o:?}");
            assert!(o.iter().any(|(n, v)| *n > 1 && *v == 0.0), "{theme:?}: the dash goes: {o:?}");
        }
    }
}

#[test]
fn a_click_on_a_box_that_is_not_mixed_toggles_it_as_before() {
    for theme in [UiTheme::Flat, UiTheme::Flora] {
        let changes = click(theme, false, false);
        assert_eq!(rv::announced_states(&changes)[0].1, vec![AccessibilityState::CheckedTrue]);
        let changes = click(theme, true, false);
        assert_eq!(rv::announced_states(&changes)[0].1, vec![AccessibilityState::CheckedFalse]);
    }
}

#[test]
fn the_toggle_callback_hears_a_checked_box_that_is_no_longer_mixed() {
    extern "C" fn record(mut data: RefAny, _: CallbackInfo, state: CheckBoxState) -> Update {
        if let Some(mut seen) = data.downcast_mut::<Vec<CheckBoxState>>() {
            seen.push(state);
        }
        Update::DoNothing
    }
    let mut log = RefAny::new(Vec::<CheckBoxState>::new());
    let cb: CheckBoxOnToggleCallbackType = record;
    let dom = CheckBox::create(false).with_mixed(true).with_on_toggle(log.clone(), cb).dom();
    let styled = StyledDom::create_from_dom(dom);
    rv::fire(&styled, node(0), EventFilter::Hover(HoverEventFilter::Click)).expect("a click");
    let seen = log.downcast_ref::<Vec<CheckBoxState>>().expect("the log").clone();
    assert_eq!(seen, vec![CheckBoxState { checked: true, mixed: false }]);
}

#[test]
fn a_mixed_box_with_a_mark_of_the_callers_own_shows_it_half_way() {
    let dom = CheckBox::create(true)
        .with_mixed(true)
        .with_theme(UiTheme::Flora)
        .dom();
    // the theme's own mark: the dash is the theme's too
    assert_eq!(dom.children.as_ref().len(), 2);
    let mut own = CheckBox::create(true).with_mixed(true).with_theme(UiTheme::Flora);
    own.content_style = Some(CssPropertyWithConditionsVec::from_vec(Vec::new())).into();
    let dom = own.dom();
    assert_eq!(dom.children.as_ref().len(), 1, "the caller's mark is all there is");
    let half = opacity_of(&dom.children.as_ref()[0]) == Some(0.5);
    assert!(half, "half-way");
}

const CHECKBOX_CONTENT_CLASS_NAME: &str = "__azul-native-checkbox-content";
