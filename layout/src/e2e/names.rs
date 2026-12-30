//! The names of component libraries and of the components in them: one rule for every way in (a new library, a
//! file with a library, a project, a subtree that becomes a component).

use azul_core::xml::ComponentMap;

/// What a name is for a library of the person's own components.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum LibraryName {
    /// Components can go into it.
    Own,
    /// The library of the built-in elements.
    Builtin,
    /// `svg:rect` in a document is the element `rect` ([`azul_core::xml::element::element_tag`]). With a library
    /// `svg` it is a component of that library, and every such element of the document is empty.
    ElementPrefix,
    /// Not letters, digits, `-` and `_` with a letter first: `a:b:card` finds no library, and `my lib:card` is no tag.
    NotAName,
}

impl LibraryName {
    pub(super) fn of(name: &str) -> Self {
        let starts_with_a_letter = name.starts_with(|c: char| c.is_ascii_alphabetic());
        if !starts_with_a_letter || !is_component_name(name) {
            Self::NotAName
        } else if name.eq_ignore_ascii_case("builtin") {
            Self::Builtin
        } else if ["svg", "html", "xhtml"].iter().any(|prefix| name.eq_ignore_ascii_case(prefix)) {
            Self::ElementPrefix
        } else {
            Self::Own
        }
    }
}

/// Whether an instance of a component of this name can stand in a document.
pub(super) fn is_component_name(name: &str) -> bool {
    !name.is_empty() && name.chars().all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_')
}

/// That components can go into a library `name`: one that `map` has, or a new one.
///
/// # Errors
/// Why there can be no new library of this name, as a sentence for the person.
pub(super) fn check_library(map: &ComponentMap, name: &str) -> Result<(), String> {
    let names = || map.libraries.as_ref().iter().map(|library| library.name.as_str());
    if names().any(|there| there == name) {
        return Ok(());
    }
    match LibraryName::of(name) {
        LibraryName::Own => {}
        LibraryName::Builtin => {
            return Err(format!(
                "Library {name:?} is part of the program and takes no other components: give your library another name"
            ))
        }
        LibraryName::ElementPrefix => {
            return Err(format!(
                "{name:?} stands before the name of an element, as in <svg:rect>: give your library another name"
            ))
        }
        LibraryName::NotAName => {
            return Err(format!(
                "{name:?} is not a valid library name (letters, digits, '-' and '_', starting with a letter)"
            ))
        }
    }
    // On a Mac and on Windows `User` and `user` are one folder of the project.
    match names().find(|there| there.eq_ignore_ascii_case(name)) {
        None => Ok(()),
        Some(there) => Err(format!(
            "There is a library {there:?}, and {name:?} would be the same folder on a Mac and on Windows: give your library another name"
        )),
    }
}

/// That `library` can have a component `name`: one that `map` has, or a new one.
///
/// # Errors
/// The name is new and cannot stand in a document, or its file is the one of another component.
pub(super) fn check_component(map: &ComponentMap, library: &str, name: &str) -> Result<(), String> {
    if map.get(library, name).is_some() {
        return Ok(());
    }
    if !is_component_name(name) {
        return Err(format!("{name:?} is not a valid component name (letters, digits, '-' and '_')"));
    }
    let same_library = map.libraries.as_ref().iter().filter(|there| there.name.as_str() == library);
    let mut names = same_library.flat_map(|there| there.components.as_ref().iter()).map(|def| def.id.name.as_str());
    names.find(|there| there.eq_ignore_ascii_case(name)).map_or(Ok(()), |there| Err(one_file(there, name)))
}

/// [`check_component`] for the components `new` of a file, which can also be in the way of each other.
///
/// # Errors
/// The first name that cannot be taken.
pub(super) fn check_components<'a>(map: &ComponentMap, library: &str, new: impl Iterator<Item = &'a str>) -> Result<(), String> {
    let mut before: Vec<&str> = Vec::new();
    for name in new {
        check_component(map, library, name)?;
        if let Some(there) = before.iter().find(|there| there.eq_ignore_ascii_case(name)) {
            return Err(one_file(there, name));
        }
        before.push(name);
    }
    Ok(())
}

/// `Card` and `card` are both `components/<library>/card.json` where the disk does not tell capital letters apart: one of them was lost.
fn one_file(there: &str, name: &str) -> String {
    format!("The components {there:?} and {name:?} would be the same file on a Mac and on Windows: give one of them another name")
}
