//! The list of the machines whose programs run here: the file `native-programs` of the store. A missing file is an empty list, and an empty list
//! takes nobody's program.
//!
//! The person at this machine writes it (`azci native allow programs NAME`), and there is no other way: no message of the network, no setting of its
//! owner, no job. A line names a machine by the id of its keys, so another machine that gets the same name later is not on the list.

use std::{
    io::Read,
    path::{Path, PathBuf},
};

use crate::{exe_ask::No, private};

const FILE: &str = "native-programs";
const MOST_BYTES: u64 = 256 << 10;

/// A machine on the list.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Allowed {
    /// The id of its keys, as the network writes it.
    pub id: String,
    /// Its name when it was put on the list, for the person who reads the list.
    pub name: String,
}

pub fn path(root: &Path) -> PathBuf {
    root.join(FILE)
}

fn parse(text: &str) -> Vec<Allowed> {
    let line = |line: &str| line.split_once(' ').filter(|(id, _)| !id.is_empty()).map(|(id, name)| Allowed { id: id.to_string(), name: name.to_string() });
    text.lines().filter_map(line).collect()
}

/// The list as it is now. An error: the file is not taken (a link, another owner, others may write in it), and then no machine is allowed.
pub fn read(root: &Path) -> Result<Vec<Allowed>, String> {
    let path = path(root);
    let Some(file) = private::open_checked(&path)? else { return Ok(Vec::new()) };
    let mut text = String::new();
    let size = file.take(MOST_BYTES + 1).read_to_string(&mut text).map_err(|e| crate::fsio::io_error(&path, &e))?;
    if size as u64 > MOST_BYTES {
        return Err(format!("{}: the file is over {MOST_BYTES} bytes", path.display()));
    }
    Ok(parse(&text))
}

fn write(root: &Path, list: &[Allowed]) -> Result<(), String> {
    private::make_folder(root).map_err(|e| crate::fsio::io_error(root, &e))?;
    let text: String = list.iter().map(|one| format!("{} {}\n", one.id, one.name)).collect();
    crate::fsio::write_whole(&path(root), text)
}

pub fn add(root: &Path, one: Allowed) -> Result<(), String> {
    crate::fsio::locked(&path(root), || {
        let mut list = read(root)?;
        list.retain(|there| there.id != one.id);
        list.push(one);
        write(root, &list)
    })
}

/// Takes the machines with this name or this id off the list, and says which.
pub fn remove(root: &Path, key: &str) -> Result<Vec<Allowed>, String> {
    crate::fsio::locked(&path(root), || {
        let (gone, stay): (Vec<Allowed>, Vec<Allowed>) = read(root)?.into_iter().partition(|one| one.name == key || one.id == key);
        if !gone.is_empty() {
            write(root, &stay)?;
        }
        Ok(gone)
    })
}

/// Whether the programs of the machine with this id run here.
pub fn admit(root: &Path, sender: &str) -> Result<(), No> {
    let list = read(root).map_err(No::List)?;
    if list.is_empty() {
        return Err(No::Off);
    }
    // an empty id stands for a sender whose key was not checked
    if !sender.is_empty() && list.iter().any(|one| one.id == sender) { Ok(()) } else { Err(No::Sender) }
}

/// The lines of `azci native list`.
pub fn text(root: &Path) -> String {
    match read(root) {
        Err(why) => format!("programs of other machines: off, the list is not taken: {why}"),
        Ok(list) if list.is_empty() => "programs of other machines: off (azci native allow programs NAME)".to_string(),
        Ok(list) => {
            let names: Vec<&str> = list.iter().map(|one| one.name.as_str()).collect();
            let walls = crate::exe_box::walls().err().map_or(String::new(), |why| format!("\nnone of them starts now: {why}"));
            format!("programs of other machines: {}{walls}", names.join(", "))
        }
    }
}

/// `azci native allow programs NAME`: the machine of the network with this name.
#[cfg(feature = "mesh")]
fn member(name: &str) -> Result<Allowed, String> {
    use crate::mesh::net::{members, util::Home};
    let home = Home::open()?;
    let (_, view) = members::load(&home)?.ok_or("this machine is in no network: azci join NAME")?;
    let found = view.named(name).ok_or_else(|| format!("no machine of the network has the name {name} (azci node ls)"))?;
    if members::own_id(&home, &view)?.to_string() == found.id_text() {
        return Err("that is this machine".to_string());
    }
    Ok(Allowed { id: found.id_text(), name: found.name.clone() })
}

#[cfg(not(feature = "mesh"))]
fn member(_: &str) -> Result<Allowed, String> {
    Err("this build of azci has no mesh, so no machine sends it a program".to_string())
}

pub fn allow(root: &Path, name: &str) -> Result<(), String> {
    crate::exe_box::walls()?;
    let one = member(name)?;
    let (id, name) = (one.id.clone(), one.name.clone());
    add(root, one)?;
    crate::say(&format!("programs that {name} ({id}) sends run here now: {}", crate::exe_box::HOW));
    Ok(())
}

pub fn forbid(root: &Path, name: &str) -> Result<(), String> {
    match remove(root, name)?.as_slice() {
        [] => Err(format!("{name} is not on the list (azci native list)")),
        gone => {
            let names: Vec<&str> = gone.iter().map(|one| one.name.as_str()).collect();
            crate::say(&format!("programs of {} run here no more", names.join(", ")));
            Ok(())
        }
    }
}

#[cfg(test)]
#[path = "exe_list_test.rs"]
mod tests;
