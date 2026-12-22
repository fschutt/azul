use super::*;

/// 2026-12-22 13:05 UTC
const NOW: u64 = 1_797_944_700;

#[test]
fn a_step_nobody_counted_is_a_gap_in_every_course() {
    let view = sample(30, NOW);
    for number in [Number::Visitors, Number::Requests, Number::ErrorShare, Number::Most, Number::Rendered] {
        let course = course(&view, &view.all, number);
        assert_eq!(course.len(), 30);
        let gaps: Vec<usize> = course.iter().enumerate().filter(|(_, (_, value))| value.is_none()).map(|(at, _)| at).collect();
        assert_eq!(gaps, [23], "{number:?}: six days ago, and only then");
        assert_eq!(course[29].0, NOW - NOW % 86_400);
    }
    assert_eq!(steps_with_a_server_missing(&view), 3, "the day nobody counted, and the two of the second server");
}

#[test]
fn a_server_that_was_added_or_taken_away_missed_no_day() {
    let mut view = sample(30, NOW);
    view.each[1].rows.iter_mut().take(25).for_each(|row| *row = None);
    assert_eq!(steps_with_a_server_missing(&view), 1, "the day nobody counted");
    view.each[0].rows[29] = None;
    assert_eq!(steps_with_a_server_missing(&view), 1, "today is not over");
    let mut view = sample(30, NOW);
    view.each[1].rows.iter_mut().skip(5).for_each(|row| *row = None);
    assert_eq!(steps_with_a_server_missing(&view), 1);
    assert_eq!(steps_with_a_server_missing(&View::of(&Book::default(), &Ask::last(30, hour_of(NOW)))), 0);
}

#[test]
fn an_hour_without_a_request_is_a_zero_and_has_no_speed() {
    let mut row = Row { servers: 1, ..Row::default() };
    row.counts.insert(count::UP_SECONDS, 3_600);
    assert_eq!([Number::Requests, Number::Visitors, Number::Errors].map(|number| of(&row, number)), [Some(0.0); 3]);
    assert_eq!([Number::ErrorShare, Number::Half, Number::Most, Number::SqlMost, Number::FunctionMost].map(|number| of(&row, number)), [None; 5]);
}

#[test]
fn visitors_a_day_are_the_mean_of_the_days_that_were_counted() {
    let view = sample(7, NOW);
    let days: Vec<u64> = view.all.rows.iter().flatten().map(|row| row.crowds[&crowds::PEOPLE]).collect();
    assert_eq!(days.len(), 6);
    let mean = days[..5].iter().sum::<u64>() as f64 / 5.0;
    assert_eq!(visitors_a_day(&view), Some(mean.round() as u64));
    // The sum of the month is the one of the days: who came twice is in it twice.
    assert_eq!(view.all.total.crowds[&crowds::PEOPLE], days.iter().sum::<u64>());
    let today = sample(1, NOW);
    assert_eq!((today.step, today.all.rows.len()), (Span::Hour, 14));
    assert_eq!(visitors_a_day(&today), today.all.total.crowds.get(&crowds::PEOPLE).copied());
    let mut first = view.clone();
    first.all.rows.iter_mut().take(6).for_each(|row| *row = None);
    assert_eq!(visitors_a_day(&first), Some(days[5]), "the first day of a site is all there is");
    assert_eq!(visitors_a_day(&View::of(&Book::default(), &Ask::last(30, hour_of(NOW)))), None);
}

#[test]
fn every_range_of_the_sample_has_numbers_and_the_file_has_every_column() {
    for days in RANGES {
        let view = sample(days, NOW);
        assert_eq!(view.each.len(), 2, "{days}");
        assert!(view.all.total.get(count::REQUESTS) > 0 && !view.names[&names::PATHS].best.is_empty(), "{days}");
        let text = view.csv(&COLUMNS);
        assert_eq!(text.lines().count(), 1 + 3 * view.all.rows.len());
        assert!(text.lines().all(|line| line.split(',').count() == 2 + COLUMNS.len()));
    }
}
