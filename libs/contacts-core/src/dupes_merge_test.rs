//! What a merge asks and what it keeps: nothing that one of the two says is gone without a question.

use super::*;
use crate::contact::Birthday;

const PLANS: [Pick; 2] = [Pick::A, Pick::B];

fn plan(pick: Pick, notes_both: bool) -> MergePlan {
    MergePlan { name: pick, company: pick, birthday: pick, photo: pick, notes: pick, notes_both }
}

/// Every contact whose company, department and job title are one of nothing, `x` and `y`.
fn companies() -> Vec<Contact> {
    let values = ["", "x", "y"];
    let mut out = Vec::new();
    for org in values {
        for department in values {
            for title in values {
                out.push(Contact { org: org.into(), department: department.into(), title: title.into(), ..Contact::default() });
            }
        }
    }
    out
}

#[test]
fn a_company_a_department_and_a_title_are_kept_or_asked_about() {
    for a in &companies() {
        for b in &companies() {
            for picked in PLANS {
                let m = merge(a, b, &plan(picked, false));
                if asks(a, b, Single::Company) {
                    // the whole block of the side that was picked, so that no department of one company stands beside the other
                    let taken = if picked == Pick::A { a } else { b };
                    assert_eq!(company(&m), company(taken));
                } else {
                    for (kept, (x, y)) in company(&m).into_iter().zip(company(a).into_iter().zip(company(b))) {
                        assert!(x.is_empty() || kept == x, "{x} of {a:?} is gone");
                        assert!(y.is_empty() || kept == y, "{y} of {b:?} is gone");
                    }
                }
            }
        }
    }
}

#[test]
fn two_photos_are_asked_about_and_one_is_kept() {
    let with = |photo: &str| Contact { photo: photo.into(), ..Contact::default() };
    let (a, b) = (with("data:image/png;base64,AAAA"), with("data:image/png;base64,BBBB"));
    assert!(asks(&a, &b, Single::Photo));
    assert_eq!(merge(&a, &b, &plan(Pick::B, false)).photo, b.photo);
    assert!(!asks(&a, &with(""), Single::Photo) && !asks(&a, &a, Single::Photo));
    assert_eq!(merge(&with(""), &b, &plan(Pick::A, false)).photo, b.photo);
}

#[test]
fn a_birthday_and_notes_of_one_are_kept_and_of_both_are_asked_about() {
    let a = Contact { birthday: Some(Birthday { year: None, month: 5, day: 2 }), notes: "one".into(), ..Contact::default() };
    let b = Contact { birthday: Some(Birthday { year: Some(1987), month: 5, day: 2 }), notes: "two".into(), ..Contact::default() };
    let none = Contact::default();
    for picked in PLANS {
        for (x, y) in [(&a, &none), (&none, &a)] {
            assert!(!asks(x, y, Single::Birthday) && !asks(x, y, Single::Notes));
            let m = merge(x, y, &plan(picked, false));
            assert_eq!((m.birthday, m.notes.as_str()), (a.birthday, "one"));
        }
    }
    assert!(asks(&a, &b, Single::Birthday) && asks(&a, &b, Single::Notes));
    assert_eq!(merge(&a, &b, &plan(Pick::B, false)).birthday, b.birthday);
    assert_eq!(merge(&a, &b, &plan(Pick::B, true)).notes, "one\ntwo");
}

#[test]
fn a_name_is_asked_about_when_the_two_are_called_differently() {
    let named = |prefix: &str, given: &str, family: &str| Contact { prefix: prefix.into(), given: given.into(), family: family.into(), ..Contact::default() };
    let (anna, imported) = (named("", "Anna", "Berg"), named("", "Anna", "Berg (imported)"));
    assert!(asks(&anna, &imported, Single::Name));
    assert_eq!(merge(&anna, &imported, &plan(Pick::B, false)).family, "Berg (imported)");
    // the same words in other parts: one of the two ways, not both together
    let (whole, split) = (named("", "Dr. Anna", "Berg"), named("Dr.", "Anna", "Berg"));
    assert!(!asks(&whole, &split, Single::Name));
    assert_eq!(merge(&whole, &split, &plan(Pick::A, false)).display_name(), "Dr. Anna Berg");
    // a company's card has no name of its own: whatever is picked, the person keeps hers
    let card = Contact { org: "Acme".into(), ..Contact::default() };
    assert!(!asks(&anna, &card, Single::Name));
    for picked in PLANS {
        for m in [merge(&anna, &card, &plan(picked, false)), merge(&card, &anna, &plan(picked, false))] {
            assert_eq!((m.display_name().as_str(), m.org.as_str()), ("Anna Berg", "Acme"));
        }
    }
    // two companies are asked about as companies
    let other = Contact { org: "Acme Ltd".into(), ..Contact::default() };
    assert!(!asks(&card, &other, Single::Name) && asks(&card, &other, Single::Company));
    assert_eq!(merge(&card, &other, &plan(Pick::B, false)).display_name(), "Acme Ltd");
}

#[test]
fn both_nicknames_are_kept_each_once() {
    let called = |nickname: &str| Contact { nickname: nickname.into(), ..Contact::default() };
    assert_eq!(merge(&called("Annie"), &called("Nana, Annie"), &MergePlan::default()).nickname, "Annie, Nana");
    assert_eq!(merge(&called(""), &called("Nana"), &MergePlan::default()).nickname, "Nana");
}
