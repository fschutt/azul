use super::*;

const V1: ClusterVersion = ClusterVersion::FIRST;
const V2: ClusterVersion = ClusterVersion::new(2);

/// Every form of today is written from the beginning on, and a form that this program does not know is never written.
#[test]
fn the_forms_of_today_are_written_and_unknown_ones_are_not() {
    for format in Format::ALL {
        let forms = format.forms();
        let last = forms.last().expect("a form");
        assert!(format.may_write(last.number, V1), "{format:?}");
        for version in [V1, V2, ClusterVersion::new(u32::MAX)] {
            assert!(!format.may_write(last.number + 1, version), "{format:?}");
        }
        assert!(
            forms.is_sorted_by_key(|form| (form.number, form.since)),
            "{format:?}"
        );
    }
    assert!(
        Format::LogEntry.may_write(3, V1),
        "the log has older entries as well"
    );
}

/// A release brings entry 8. It is read from the first day on, and written from version 2 on.
#[test]
fn a_new_form_is_read_first_and_written_later() {
    let forms = [
        from_the_beginning(7),
        Form {
            number: 8,
            since: V2,
        },
    ];
    for (number, version, written) in [
        (7, V1, true),
        (8, V1, false),
        (8, V2, true),
        (7, V2, true),
        (9, V2, false),
    ] {
        assert_eq!(
            may_write(&forms, number, version),
            written,
            "{number} at {version}"
        );
    }
}
