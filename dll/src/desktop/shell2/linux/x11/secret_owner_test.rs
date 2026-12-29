//! What a clipboard history hears when it asks the owner of a copied password, without an X server: the names are numbered
//! here as the server would.

use azul_layout::managers::selection::ClipboardContent;
use x11rb::protocol::xproto::Atom;

use super::{Answer, Offers};
use crate::desktop::shell2::common::clipboard::ClipboardCopy;

/// The names in the order they were asked for: the place, from 1 on, is the number.
#[derive(Default)]
struct Names(Vec<String>);

impl Names {
    fn atom_of(&mut self, name: &str) -> Atom {
        let place = self
            .0
            .iter()
            .position(|known| known == name)
            .unwrap_or_else(|| {
                self.0.push(name.to_owned());
                self.0.len() - 1
            });
        Atom::try_from(place).expect("a few names") + 1
    }
}

fn offers_of(text: &str, names: &mut Names) -> Offers {
    let copy = ClipboardCopy::of(&ClipboardContent {
        plain_text: text.into(),
        concealed: true,
        ..Default::default()
    })
    .expect("a text can be copied");
    match Offers::new(&copy, |name| {
        Ok::<_, core::convert::Infallible>(names.atom_of(name))
    }) {
        Ok(offers) => offers,
        Err(never) => match never {},
    }
}

#[test]
fn a_clipboard_history_that_asks_for_the_hint_reads_that_this_is_a_secret() {
    let mut names = Names::default();
    let offers = offers_of("hunter2", &mut names);

    // As Klipper does it: first what there is, then the hint.
    let hint = names.atom_of("x-kde-passwordManagerHint");
    let Answer::Names(there) = offers.answer(names.atom_of("TARGETS")) else {
        panic!("TARGETS is answered with the names");
    };
    assert!(
        there.contains(&hint),
        "the hint is not among {there:?} of {:?}",
        names.0
    );
    assert_eq!(offers.answer(hint), Answer::Bytes(b"secret"));
}

#[test]
fn the_password_itself_is_still_pasted_under_every_name_of_plain_text() {
    let mut names = Names::default();
    let offers = offers_of("hunter2", &mut names);
    for name in ["UTF8_STRING", "text/plain", "text/plain;charset=utf-8"] {
        assert_eq!(
            offers.answer(names.atom_of(name)),
            Answer::Bytes(b"hunter2"),
            "{name}"
        );
    }
    // A picture was never copied: no is said, not the password.
    assert_eq!(
        offers.answer(names.atom_of("image/png")),
        Answer::NotOffered
    );
}
