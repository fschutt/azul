//! The page view's arithmetic: how a sheet is cut into pages, where a chart stands on its page and how a changed frame is saved. No window.

use super::*;

fn chart_at(row: i32, column: i32) -> ChartSpec {
    ChartSpec { id: 1, row, column, ..ChartSpec::default() }
}

#[test]
fn a_page_holds_27_rows_of_10_columns_inside_its_margins() {
    assert_eq!(rows_per_page(), 27);
    assert_eq!(columns_per_page(), 10);
    let room = content();
    assert_eq!((room.x, room.y, room.width, room.height), (48.0, 48.0, 1027.0, 698.0));
}

#[test]
fn a_small_sheet_is_one_page_and_a_long_one_runs_down_a_band_of_columns_first() {
    assert_eq!(layout((20, 5), &[]).count(), 1);
    assert_eq!(layout((0, 0), &[]).count(), 1, "an empty sheet has its one page");
    let long = layout((60, 5), &[]);
    assert_eq!((long.row_bands, long.column_bands), (3, 1));
    let wide = layout((60, 12), &[]);
    assert_eq!(wide.count(), 6);
    let pages = wide.pages();
    assert_eq!((pages[0].first_row, pages[0].first_column), (1, 1));
    assert_eq!((pages[1].first_row, pages[1].first_column), (28, 1), "the second page is under the first");
    assert_eq!((pages[3].first_row, pages[3].first_column), (1, 11), "the next band of columns starts after the last row band");
    assert!(pages[4].holds(30, 12) && !pages[4].holds(30, 5));
}

#[test]
fn a_sheet_past_the_most_pages_is_cut_off_at_the_last() {
    let huge = layout((1_000_000, 16_000), &[]);
    assert!(huge.count() <= usize::try_from(MAX_PAGES).unwrap(), "{} pages", huge.count());
    assert_eq!(huge.page(usize::MAX).index, huge.count() - 1);
}

#[test]
fn a_chart_below_the_data_gets_the_pages_it_needs() {
    let low = ChartSpec { page_height: 300, ..chart_at(70, 2) };
    let l = layout((10, 3), &[&low]);
    assert_eq!(l.row_bands, 3, "a chart that starts in row 71 needs the third band of rows");
    let (page, frame) = frame_of(&low, &l);
    assert_eq!(page, 2);
    assert!(frame.y + frame.height <= PAGE_HEIGHT - MARGIN + 0.01, "its frame is held inside the margins of that page");
}

#[test]
fn a_chart_held_inside_its_page_adds_no_blank_page() {
    // 240 px high from row 19 on: it ends below the 27 rows of the cells, but the page holds it inside its margins
    let low = chart_at(18, 2);
    let l = layout((10, 3), &[&low]);
    assert_eq!(l.count(), 1, "a held chart on a one-page sheet leaves one page");
    assert_eq!(frame_of(&low, &l).0, 0);
    // 360 px wide from column 9 on: past the 10 columns of the cells, inside the margins of the page
    let right = chart_at(3, 8);
    let l = layout((10, 3), &[&right]);
    assert_eq!(l.count(), 1);
    assert_eq!(frame_of(&right, &l).0, 0);
}

#[test]
fn a_chart_stands_at_the_bottom_right_corner_of_its_anchor_on_the_page_that_holds_it() {
    let chart = chart_at(3, 3);
    let l = layout((10, 5), &[&chart]);
    let (page, frame) = frame_of(&chart, &l);
    assert_eq!(page, 0);
    assert_eq!((frame.x, frame.y), (48.0 + 300.0, 48.0 + 75.0), "the corner of C3 is 3 columns and 3 rows in");
    assert_eq!((frame.width, frame.height), (360.0, 240.0));
    let down = chart_at(30, 2);
    let (page, frame) = frame_of(&down, &layout((40, 5), &[&down]));
    assert_eq!(page, 1, "row 30 is on the second page");
    assert_eq!(frame.y, 48.0 + (30.0 - 27.0) * 25.0);
}

#[test]
fn a_frame_that_would_stand_over_the_edge_is_held_inside_the_margins() {
    let chart = ChartSpec { page_dx: 5000, page_dy: -5000, ..chart_at(3, 3) };
    let (_, frame) = frame_of(&chart, &layout((10, 5), &[&chart]));
    assert!(frame.x + frame.width <= PAGE_WIDTH - MARGIN + 0.01);
    assert!(frame.y >= MARGIN);
    let tiny = held(Frame { x: 0.0, y: 0.0, width: 1.0, height: 1.0 });
    assert_eq!((tiny.width, tiny.height), (MIN_WIDTH as f32, MIN_HEIGHT as f32));
    assert_eq!((tiny.x, tiny.y), (MARGIN, MARGIN));
}

#[test]
fn a_frame_is_saved_as_an_offset_from_the_anchor_and_reads_back_the_same() {
    let mut chart = chart_at(3, 3);
    let l = layout((10, 5), &[&chart]);
    let page = l.page(0);
    place(&mut chart, &page, Frame { x: 500.0, y: 200.0, width: 400.0, height: 260.0 });
    assert_eq!((chart.page_dx, chart.page_dy), (500 - 48 - 300, 200 - 48 - 75));
    assert_eq!((chart.page_width, chart.page_height), (400, 260));
    let (on, frame) = frame_of(&chart, &layout((10, 5), &[&chart]));
    assert_eq!(on, 0);
    assert_eq!((frame.x, frame.y, frame.width, frame.height), (500.0, 200.0, 400.0, 260.0));
}

#[test]
fn the_frame_follows_the_anchor_when_the_anchor_moves() {
    let mut chart = ChartSpec { page_dx: 40, page_dy: 10, ..chart_at(3, 3) };
    let before = frame_of(&chart, &layout((10, 5), &[&chart])).1;
    chart.row += 2;
    let after = frame_of(&chart, &layout((10, 5), &[&chart])).1;
    assert_eq!(after.x, before.x);
    assert_eq!(after.y, before.y + 2.0 * ROW_PX);
}

#[test]
fn the_charts_of_a_page_are_the_ones_whose_frames_lie_on_it_in_drawing_order() {
    let a = chart_at(3, 3);
    let b = chart_at(30, 2);
    let c = chart_at(5, 5);
    let all = [&a, &b, &c];
    let l = layout((40, 5), &all);
    let first = charts_on(&all, &l, 0);
    assert_eq!(first.iter().map(|(i, _)| *i).collect::<Vec<_>>(), vec![0, 2]);
    let second = charts_on(&all, &l, 1);
    assert_eq!(second.iter().map(|(i, _)| *i).collect::<Vec<_>>(), vec![1]);
}

#[test]
fn the_two_modes_have_the_words_of_the_writer() {
    assert_eq!(ViewMode::default(), ViewMode::Flow);
    assert_eq!(ViewMode::Flow.key(), "azsheets-flow-layout");
    assert_eq!(ViewMode::Pages.key(), "azsheets-page-layout");
    assert_ne!(ViewMode::Flow.icon(), ViewMode::Pages.icon());
}
