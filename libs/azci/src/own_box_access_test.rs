use std::cell::RefCell;

use super::*;
use crate::scratch::Scratch;

/// The access lists of a system that a test makes up. A list belongs to the file and not to its name, as in the kernel.
#[derive(Default)]
pub struct Table {
    lists: RefCell<BTreeMap<u64, Vec<u8>>>,
    keeps: Keeps,
}

#[derive(Clone, Copy, Default, PartialEq, Eq)]
pub enum Keeps {
    #[default]
    Lists,
    None,
    /// It says yes to a list and drops it.
    AndDropsThem,
}

impl Table {
    pub fn that(keeps: Keeps) -> Table {
        Table { lists: RefCell::default(), keeps }
    }

    #[cfg(unix)]
    fn number(file: &Path) -> Result<u64, NoList> {
        fs::metadata(file).map(|meta| std::os::unix::fs::MetadataExt::ino(&meta)).map_err(|e| NoList::Failed(e.to_string()))
    }

    /// One file of each test has a list, so it needs no number where the system gives none.
    #[cfg(not(unix))]
    fn number(_: &Path) -> Result<u64, NoList> {
        Ok(0)
    }
}

impl Lists for Table {
    fn read(&self, file: &Path) -> Result<Vec<u8>, NoList> {
        match self.keeps {
            Keeps::None => Err(NoList::NotKept),
            Keeps::Lists | Keeps::AndDropsThem => self.lists.borrow().get(&Table::number(file)?).cloned().ok_or(NoList::None),
        }
    }

    fn write(&self, file: &Path, list: &[u8]) -> Result<(), NoList> {
        match self.keeps {
            Keeps::None => return Err(NoList::NotKept),
            Keeps::Lists => drop(self.lists.borrow_mut().insert(Table::number(file)?, list.to_vec())),
            Keeps::AndDropsThem => {}
        }
        Ok(())
    }

    fn end(&self, file: &Path) -> Result<(), NoList> {
        match self.keeps {
            Keeps::None => Err(NoList::NotKept),
            Keeps::Lists | Keeps::AndDropsThem => self.lists.borrow_mut().remove(&Table::number(file)?).map(drop).ok_or(NoList::None),
        }
    }
}

fn file(name: &str) -> (Scratch, std::path::PathBuf) {
    let folder = Path::new(env!("CARGO_MANIFEST_DIR")).join(format!("../../target/azci-box-access-{name}-{}", std::process::id()));
    let _ = fs::remove_dir_all(&folder);
    fs::create_dir_all(&folder).unwrap();
    let file = folder.join("azci");
    fs::write(&file, "a program").unwrap();
    (Scratch::new(folder), file)
}

fn users(uids: &[u32]) -> Access {
    Access::Named(Named { users: uids.iter().map(|uid| (*uid, May::Start)).collect(), groups: BTreeMap::new() })
}

/// The bytes that `setfacl -m u:1000:r-x,u:1001:r-x,g:27:r-x` writes into a file of mode 0750, as `getfattr -n system.posix_acl_access` shows them.
#[test]
fn a_list_has_the_bytes_of_the_kernel() {
    let access = Access::Named(Named { users: [(1001, May::Start), (1000, May::Start)].into(), groups: [(27, May::Start)].into() });
    let hex = "02000000 01000700ffffffff 02000500e8030000 02000500e9030000 04000500ffffffff 080005001b000000 10000500ffffffff 20000000ffffffff".replace(' ', "");
    let bytes: Vec<u8> = (0..hex.len()).step_by(2).map(|at| u8::from_str_radix(&hex[at..at + 2], 16).unwrap()).collect();
    let Access::Named(named) = &access else { panic!("{access:?}") };
    assert_eq!(bytes_of(named), bytes);
    assert_eq!(read_bytes(&bytes), Ok(access));
}

#[test]
fn a_list_that_azci_does_not_understand_is_an_error_and_never_an_empty_one() {
    let good = bytes_of(&Named { users: [(1000, May::Start)].into(), groups: BTreeMap::new() });
    let with = |change: &dyn Fn(&mut Vec<u8>)| {
        let mut bytes = good.clone();
        change(&mut bytes);
        read_bytes(&bytes)
    };
    for (what, said) in [
        ("empty", with(&|bytes| bytes.clear())),
        ("another version", with(&|bytes| bytes[0] = 3)),
        ("half a line", with(&|bytes| bytes.truncate(good.len() - 3))),
        ("a line of another kind", with(&|bytes| bytes[12] = 0x40)),
    ] {
        assert!(said.is_err(), "{what}: {said:?}");
    }
    // the line of the account says that it may start the file, and the most that any line gives says that it may not
    let mask = good.len() - 16;
    assert_eq!(with(&|bytes| bytes[mask + 2] = 4), Ok(Access::Named(Named { users: [(1000, May::Nothing)].into(), groups: BTreeMap::new() })));
    // the line of all the others lets them in, so nobody is left out
    assert_eq!(with(&|bytes| bytes[mask + 10] = 5), Ok(Access::Everyone));
}

#[test]
fn an_account_that_nobody_named_may_not_start_the_copy() {
    let access = Access::Named(Named { users: [(1000, May::Start), (1002, May::Nothing)].into(), groups: [(27, May::Start)].into() });
    assert!(access.lets(1000, &[]) && access.lets(0, &[]));
    assert!(!access.lets(1001, &[]) && !access.lets(1001, &[1000]), "the group with the number of an account is not that account");
    assert!(access.lets(1001, &[100, 27]) && !access.lets(1002, &[27]), "the line of the account decides alone");
    assert!(!Access::Named(Named::default()).lets(1000, &[1000]) && Access::Everyone.lets(1001, &[]));
}

#[test]
fn a_file_system_without_lists_gets_only_the_open_file_that_somebody_asked_for() {
    let (_folder, file) = file("no-lists");
    let none = Table::that(Keeps::None);
    let why = give(&file, &users(&[1000]), &none).unwrap_err();
    assert!(why.contains("no access lists") && why.contains("--everyone"), "{why}");
    #[cfg(unix)]
    assert_eq!(of(&file, &none), Ok(Access::Named(Named::default())), "it was closed, and nobody opened it again");
    assert!(give(&file, &users(&[1000]), &Table::that(Keeps::AndDropsThem)).is_err(), "a list that was dropped is not taken for given");
    #[cfg(unix)]
    {
        assert_eq!(give(&file, &Access::Everyone, &none), Ok(()));
        assert_eq!((of(&file, &none), mode_of(&file).unwrap() & 0o777), (Ok(Access::Everyone), 0o755));
    }
}

/// With the lists of the real kernel. The account of the test is the only one that a box of a native job knows, so it is the one in the list.
#[cfg(target_os = "linux")]
#[test]
fn the_kernel_keeps_the_list_and_closes_the_file_to_the_others() {
    let (_folder, file) = file("kernel");
    set_mode(&file, 0o755).unwrap();
    let access = users(&[crate::native_linux::current_uid()]);
    assert_eq!(give(&file, &access, &OfTheKernel), Ok(()));
    assert_eq!((of(&file, &OfTheKernel), mode_of(&file).unwrap() & 0o777), (Ok(access.clone()), 0o750));
    // the list goes with the file to its new name
    let place = file.with_file_name("in-its-place");
    fs::rename(&file, &place).unwrap();
    assert_eq!(of(&place, &OfTheKernel), Ok(access));
    assert_eq!(give(&place, &Access::Everyone, &OfTheKernel), Ok(()));
    assert_eq!((of(&place, &OfTheKernel), mode_of(&place).unwrap() & 0o777), (Ok(Access::Everyone), 0o755));
}

#[test]
fn an_account_is_a_plain_name_and_not_root() {
    assert_eq!(Account::new("ci-1", 1000), Ok(Account { name: "ci-1".to_string(), uid: 1000 }));
    for (name, uid) in [("", 1000), ("-r", 1000), ("../ada", 1000), ("ada bob", 1000), ("root", 0), ("toor", 0)] {
        assert!(Account::new(name, uid).is_err(), "{name}");
    }
    assert!(Account::named("no-such-account-of-azci").is_err());
}
