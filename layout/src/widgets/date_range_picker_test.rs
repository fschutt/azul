use azul_core::dom::Dom;

use super::*;
use crate::widgets::themes::UiTheme;

fn picker(view: DateRangePickerView) -> Dom {
    let today = DatePickerState { year: 2026, month: 3, day: 5 };
    DateRangePicker::create(view, today).with_theme(UiTheme::Flat).dom()
}

fn find<'a>(dom: &'a Dom, class: &str) -> Option<&'a Dom> {
    if dom.root.has_class(class) {
        return Some(dom);
    }
    dom.children.as_ref().iter().find_map(|child| find(child, class))
}

fn count(dom: &Dom, class: &str) -> usize {
    usize::from(dom.root.has_class(class))
        + dom.children.as_ref().iter().map(|child| count(child, class)).sum::<usize>()
}

#[test]
fn a_range_picker_is_one_calendar_with_both_arrows_in_its_header() {
    let dom = picker(DateRangePickerView::create(2026, 3));
    assert_eq!(count(&dom, DATE_RANGE_MONTH_CLASS), 1, "one calendar, not two side by side");
    let month = find(&dom, DATE_RANGE_MONTH_CLASS).expect("the calendar");
    let header = &month.children.as_ref()[0];
    assert_eq!(header.children.as_ref().len(), 3, "previous arrow, month name, next arrow");
}

#[test]
fn nothing_picked_has_no_hint_and_one_day_picked_is_just_that_day() {
    let view = DateRangePickerView::create(2026, 3);
    assert_eq!(summary_text(&view, None).as_str(), "");
    let day = DatePickerState { year: 2026, month: 3, day: 10 };
    let anchored = DateRangePickerView { anchor: OptionDatePickerState::Some(day), ..view };
    assert_eq!(crate::engine_words::in_english(&summary_text(&anchored, None)), "10 Mar 2026");
    let range = DateRange::create(day, DatePickerState { year: 2026, month: 3, day: 14 });
    assert_eq!(
        crate::engine_words::in_english(&summary_text(&DateRangePickerView::with_range(range), None)),
        "10 Mar 2026 \u{2013} 14 Mar 2026"
    );
}
