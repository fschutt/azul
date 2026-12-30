//! The folders and files that only this user opens: the store folder, the node folder, the files of a job and the pid files of a run.
//!
//! A folder is made with mode 0700 and a file with mode 0600, whatever the umask of the user: [`close_umask`] closes the umask of the
//! process, and [`like_the_user`] gives the umask of the user back to the programs that do the work of the user. [`check_root`] checks a
//! folder that is there: it belongs to the user that runs azci, and only that user writes in it. [`check_above`] checks the folder above
//! the default node folder (`~/.azlin`): an account that can write there can swap the folder of azci for its own.

use std::fs::{self, File, OpenOptions};
use std::io::{self, Write};
use std::path::{Path, PathBuf};

/// `fs::write`, with mode 0600 for a file that is new.
pub fn write(path: &Path, bytes: impl AsRef<[u8]>) -> io::Result<()> {
    create(path)?.write_all(bytes.as_ref())
}

/// A file that is new, with mode 0600 from its first byte: an error when the name is taken (a link at the name counts as taken).
pub fn create_new(path: &Path) -> io::Result<File> {
    options().write(true).create_new(true).open(path)
}

/// `File::create`, with mode 0600 for a file that is new.
pub fn create(path: &Path) -> io::Result<File> {
    options().write(true).create(true).truncate(true).open(path)
}

/// A file for a lock: made with mode 0600 when it is missing, and left as it is when it is there. A link at the name is refused, and so is a pipe or a
/// device: whoever puts one there would choose which file azci makes (`/tmp/azci-x/alive`, a link to a file that does not exist yet), or make azci wait.
pub fn options_for_lock(path: &Path) -> io::Result<File> {
    let mut options = options();
    options.write(true).create(true).truncate(false);
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::custom_flags(&mut options, libc::O_NOFOLLOW | libc::O_NONBLOCK | libc::O_NOCTTY);
    #[cfg(windows)]
    std::os::windows::fs::OpenOptionsExt::custom_flags(&mut options, windows_sys::Win32::Storage::FileSystem::FILE_FLAG_OPEN_REPARSE_POINT);
    let no_file = || io::Error::new(io::ErrorKind::InvalidInput, "a link or something else that is no file stands where the lock belongs");
    let file = match options.open(path) {
        Err(_) if fs::symlink_metadata(path).is_ok_and(|meta| !meta.is_file()) => return Err(no_file()),
        opened => opened?,
    };
    if file.metadata()?.is_file() { Ok(file) } else { Err(no_file()) }
}

/// A file opened for appending, made with mode 0600 when it is missing.
pub fn append(path: &Path) -> io::Result<File> {
    options().append(true).create(true).open(path)
}

fn options() -> OpenOptions {
    let mut options = OpenOptions::new();
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    options
}

/// Makes a folder and the folders above it that are missing, each with mode 0700.
pub fn make_folder(folder: &Path) -> io::Result<()> {
    #[cfg(unix)]
    {
        use std::os::unix::fs::DirBuilderExt;
        fs::DirBuilder::new().recursive(true).mode(0o700).create(folder)
    }
    #[cfg(not(unix))]
    {
        let top = topmost_missing(folder);
        fs::create_dir_all(folder)?;
        if let Some(top) = top {
            restrict_to_user(&top);
        }
        Ok(())
    }
}

/// A new folder in the folder for temporary files, for this user alone. It goes with this value.
///
/// On Linux all users of a computer share the folder above it. So its name has random letters, and a name that is taken is an error: whoever made a
/// folder there first could have put links into it.
pub struct NewFolder(PathBuf);

impl NewFolder {
    /// `azci-update-` gives `/tmp/azci-update-k3Vx...`.
    pub fn in_temp(front: &str) -> Result<NewFolder, String> {
        let path = std::env::temp_dir().join(crate::door_secrets::word(front)?);
        make_new_folder(&path).map_err(|e| crate::fsio::io_error(&path, &e))?;
        Ok(NewFolder(path))
    }

    pub fn path(&self) -> &Path {
        &self.0
    }
}

impl Drop for NewFolder {
    fn drop(&mut self) {
        // drop: small files in the folder for temporary files, which the system empties
        let _ = fs::remove_dir_all(&self.0);
    }
}

/// Makes one folder with mode 0700. A name that is taken is an error.
fn make_new_folder(folder: &Path) -> io::Result<()> {
    #[cfg(unix)]
    {
        use std::os::unix::fs::DirBuilderExt;
        fs::DirBuilder::new().mode(0o700).create(folder)
    }
    #[cfg(not(unix))]
    {
        fs::create_dir(folder)?;
        restrict_to_user(folder);
        Ok(())
    }
}

/// The folder at the top of the part of `folder` that is missing, `None` when `folder` is there.
#[cfg(any(not(unix), test))]
fn topmost_missing(folder: &Path) -> Option<PathBuf> {
    folder.ancestors().take_while(|ancestor| !ancestor.as_os_str().is_empty() && !ancestor.exists()).last().map(Path::to_path_buf)
}

/// The arguments of `icacls` that leave a folder and everything made below it to one user: the rights of the folder above stop at this
/// folder (inheritance is removed), and `user` has all rights.
#[cfg(any(not(unix), test))]
fn icacls_arguments(folder: &Path, user: &str) -> Vec<String> {
    vec![folder.display().to_string(), "/inheritance:r".to_string(), "/grant:r".to_string(), format!("{user}:(OI)(CI)F")]
}

/// A folder that was just made is left to the user that runs azci: files and folders below it belong to that user alone.
#[cfg(not(unix))]
fn restrict_to_user(folder: &Path) {
    let Some(name) = std::env::var("USERNAME").ok().filter(|name| !name.is_empty()) else { return };
    let user = match std::env::var("USERDOMAIN") {
        Ok(domain) if !domain.is_empty() => format!("{domain}\\{name}"),
        _ => name,
    };
    let words = icacls_arguments(folder, &user);
    // drop: the folder then keeps the access of the one that it lies in, which is that of the user
    let _ = crate::question::answer(azlin_run_program::Program::of_the_system("icacls"), &words.iter().map(String::as_str).collect::<Vec<_>>());
}

/// The variable that keeps the umask of the user for the programs that azci starts for the user.
pub const UMASK_VARIABLE: &str = "AZCI_ORIGINAL_UMASK";

/// Closes the umask of this process to 077: every file that azci makes is 0600 and every folder 0700 from the first moment, whatever the
/// umask of the user was. The umask the process had is the answer.
pub fn close_umask() -> u32 {
    #[cfg(unix)]
    {
        // SAFETY: umask only sets the mask of this process and always succeeds.
        let was = unsafe { libc::umask(0o077) };
        u32::try_from(was).unwrap_or(0o022)
    }
    #[cfg(not(unix))]
    {
        0o022
    }
}

/// The umask of the user that started azci: the variable when an azci that started this one set it, else the answer of [`close_umask`].
pub fn user_umask(variable: Option<&str>, closed: u32) -> u32 {
    variable.and_then(|text| u32::from_str_radix(text.trim(), 8).ok()).filter(|mask| *mask <= 0o777).unwrap_or(closed)
}

fn noted_umask() -> Option<String> {
    std::env::var(UMASK_VARIABLE).ok()
}

/// The umask that the user has himself, as `main` noted it at the start; `closed` when nobody noted one.
pub fn umask_of_the_user(closed: u32) -> u32 {
    user_umask(noted_umask().as_deref(), closed)
}

/// A program that runs the work of the user (a step, a hook, the compiler of a build) gets the umask of the user back, so that its
/// files are the ones the user expects.
pub fn like_the_user(command: &mut std::process::Command) {
    like_the_user_from(command, noted_umask().as_deref());
}

/// [`like_the_user`] with the text of the umask given (octal digits).
pub fn like_the_user_from(command: &mut std::process::Command, text: Option<&str>) {
    #[cfg(unix)]
    {
        use std::os::unix::process::CommandExt;
        let kept = text.and_then(|text| u32::from_str_radix(text.trim(), 8).ok()).filter(|mask| *mask <= 0o777);
        if let Some(mask) = kept.and_then(|mask| libc::mode_t::try_from(mask).ok()) {
            // SAFETY: the closure runs in the child before the program starts and calls umask only, which is safe there.
            unsafe {
                command.pre_exec(move || {
                    libc::umask(mask);
                    Ok(())
                });
            }
        }
    }
    #[cfg(not(unix))]
    {
        let _ = (command, text);
    }
}

/// The folder of a store, made with mode 0700 when it is missing, and checked as [`check_root`] does.
pub fn open_root(root: &Path) -> Result<(), String> {
    if let Err(e) = make_folder(root) {
        return Err(format!("{}: {e}", root.display()));
    }
    check_root(root)
}

/// [`open_root`] for several folders, and [`check_above`] for the folders above them: every refusal is one line with its own command,
/// and all of them are told at once.
pub fn open_all(roots: &[&Path], above: &[&Path]) -> Result<(), String> {
    let mut told: Vec<String> = roots.iter().filter_map(|root| open_root(root).err()).collect();
    told.extend(above.iter().filter_map(|folder| check_above(folder).err()));
    if told.is_empty() {
        Ok(())
    } else {
        Err(told.join("\n"))
    }
}

/// [`check_root`] for several folders and [`check_above`] for the folders above them, told like [`open_all`].
pub fn check_all(roots: &[&Path], above: &[&Path]) -> Result<(), String> {
    let mut told: Vec<String> = roots.iter().filter_map(|root| check_root(root).err()).collect();
    told.extend(above.iter().filter_map(|folder| check_above(folder).err()));
    if told.is_empty() {
        Ok(())
    } else {
        Err(told.join("\n"))
    }
}

/// Checks a folder that is there (a folder that is missing passes): the folder is opened first, and its owner and mode are read from the
/// open handle. A link where the folder belongs is refused by its name. The folder belongs to the user that runs azci (root runs in a
/// folder of any owner), and the write bits of group and others are clear. The refusal names the folder and its mode and gives the
/// chmod command. A folder that others can read keeps its mode.
pub fn check_root(root: &Path) -> Result<(), String> {
    #[cfg(unix)]
    {
        use std::os::unix::fs::{MetadataExt, OpenOptionsExt};
        let opened = OpenOptions::new().read(true).custom_flags(libc::O_DIRECTORY | libc::O_NOFOLLOW).open(root);
        let handle = match opened {
            Ok(handle) => handle,
            Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(()),
            Err(e) => {
                if fs::symlink_metadata(root).is_ok_and(|meta| meta.file_type().is_symlink()) {
                    let real = fs::canonicalize(root).map_or(String::new(), |real| format!("; name the folder itself: {}", real.display()));
                    return Err(format!("{}: a link stands where the folder belongs, and AzCI keeps its files in the folder itself{real}", root.display()));
                }
                return Err(format!("{}: {e}", root.display()));
            }
        };
        let meta = handle.metadata().map_err(|e| format!("{}: {e}", root.display()))?;
        // SAFETY: geteuid reads the user id of this process and always succeeds.
        let me = unsafe { libc::geteuid() };
        if meta.uid() != me && me != 0 {
            return Err(format!("{}: the folder belongs to another account (user id {}), and AzCI keeps its files in a folder of the user that runs it", root.display(), meta.uid()));
        }
        let mode = meta.mode() & 0o7777;
        if mode & 0o022 != 0 {
            return Err(format!(
                "{}: the folder has mode {mode:04o}, and other accounts can write in it, so its files may have been changed. Look through it, then run: chmod 700 {}",
                root.display(),
                root.display()
            ));
        }
    }
    #[cfg(not(unix))]
    {
        let _ = root;
    }
    Ok(())
}

/// Makes the folder `name` in `above`, in which only this user writes, and gives its path. A folder that is there already is an error: somebody else can have
/// made it. `above` is a real path (without links); it may be a folder that everybody writes in, as `/tmp` is, when it keeps the entries of one account from
/// the others. A folder that another account can swap for its own, there or further up, is refused.
pub fn make_own_folder(above: &Path, name: &str) -> Result<PathBuf, String> {
    let folder = above.join(name);
    #[cfg(unix)]
    {
        use std::os::unix::fs::{DirBuilderExt, MetadataExt};
        // SAFETY: geteuid reads the user id of this process and always succeeds.
        let me = unsafe { libc::geteuid() };
        for part in above.ancestors() {
            let meta = fs::symlink_metadata(part).map_err(|e| format!("{}: {e}", part.display()))?;
            swap_verdict(part, meta.uid(), meta.mode() & 0o7777, me)?;
        }
        fs::DirBuilder::new().mode(0o700).create(&folder).map_err(|e| format!("{}: {e}", folder.display()))?;
        check_own(&folder)?;
    }
    #[cfg(not(unix))]
    {
        fs::create_dir(&folder).map_err(|e| format!("{}: {e}", folder.display()))?;
        restrict_to_user(&folder);
    }
    Ok(folder)
}

/// The judgment of [`make_own_folder`] for a folder on the way: only this user and root can put another entry in the place of one that lies in it.
pub fn swap_verdict(folder: &Path, owner: u32, mode: u32, me: u32) -> Result<(), String> {
    if owner != me && owner != 0 {
        return Err(format!("{}: the folder belongs to another account (user id {owner}), which can swap what lies in it", folder.display()));
    }
    if mode & 0o022 != 0 && mode & 0o1000 == 0 {
        return Err(format!("{}: the folder has mode {mode:04o}, so other accounts can swap what lies in it", folder.display()));
    }
    Ok(())
}

/// Whether a folder is one that this user made and nobody else writes in. A link to one is none, and root is asked like everybody else.
pub fn check_own(folder: &Path) -> Result<(), String> {
    #[cfg(unix)]
    {
        use std::os::unix::fs::{MetadataExt, OpenOptionsExt};
        let failed = |e: io::Error| format!("{}: {e}", folder.display());
        let handle = OpenOptions::new().read(true).custom_flags(libc::O_DIRECTORY | libc::O_NOFOLLOW).open(folder).map_err(failed)?;
        let meta = handle.metadata().map_err(failed)?;
        // SAFETY: geteuid reads the user id of this process and always succeeds.
        let me = unsafe { libc::geteuid() };
        if meta.uid() != me {
            return Err(format!("{}: the folder belongs to another account (user id {})", folder.display(), meta.uid()));
        }
        if meta.mode() & 0o022 != 0 {
            return Err(format!("{}: other accounts can write in this folder", folder.display()));
        }
    }
    #[cfg(not(unix))]
    {
        let _ = folder;
    }
    Ok(())
}

/// Whether this is root in the name of another user (`sudo`): what it writes into the folders of that user, the user cannot write again.
pub fn is_by_sudo() -> bool {
    #[cfg(unix)]
    {
        // SAFETY: geteuid reads the user id of this process and always succeeds.
        let me = unsafe { libc::geteuid() };
        me == 0 && std::env::var_os("SUDO_UID").is_some_and(|user| user != "0")
    }
    #[cfg(not(unix))]
    {
        false
    }
}

/// Opens a file that holds a list the user keeps (the list of native programs): `None` when the file is missing. The file is opened
/// first, a link where the file belongs is refused by its name, and its type, owner and mode are read from the open handle, so the
/// text that is read from the handle is the text that was checked. The open returns at once for a pipe or a device that stands in
/// place of the file, and the type check then refuses it.
pub fn open_checked(path: &Path) -> Result<Option<File>, String> {
    #[cfg(unix)]
    {
        use std::os::unix::fs::{MetadataExt, OpenOptionsExt};
        let handle = match OpenOptions::new().read(true).custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK | libc::O_NOCTTY).open(path) {
            Ok(handle) => handle,
            Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(None),
            Err(e) => {
                if fs::symlink_metadata(path).is_ok_and(|meta| meta.file_type().is_symlink()) {
                    return Err(format!("{}: a link stands where the file belongs, and AzCI reads the file itself", path.display()));
                }
                return Err(format!("{}: {e}", path.display()));
            }
        };
        let meta = handle.metadata().map_err(|e| format!("{}: {e}", path.display()))?;
        // SAFETY: geteuid reads the user id of this process and always succeeds.
        let me = unsafe { libc::geteuid() };
        file_verdict(path, meta.is_file(), meta.uid(), meta.mode() & 0o7777, me)?;
        Ok(Some(handle))
    }
    #[cfg(not(unix))]
    {
        Ok(File::open(path).ok())
    }
}

/// [`open_checked`] for a file that is read by someone else (the audit file): the check alone.
pub fn check_file(path: &Path) -> Result<(), String> {
    open_checked(path).map(|_| ())
}

/// [`check_file`] for several files, told like [`check_all`]: one line for each refusal, with its own command.
pub fn check_files(files: &[PathBuf]) -> Result<(), String> {
    let told: Vec<String> = files.iter().filter_map(|file| check_file(file).err()).collect();
    if told.is_empty() {
        Ok(())
    } else {
        Err(told.join("\n"))
    }
}

/// The judgment of [`open_checked`] for the type, the owner and the mode that were read: a regular file of the user that runs azci,
/// with every bit of group and others clear.
pub fn file_verdict(path: &Path, is_file: bool, owner: u32, mode: u32, me: u32) -> Result<(), String> {
    if !is_file {
        return Err(format!("{}: this is not a regular file, and AzCI keeps its list in a file", path.display()));
    }
    if owner != me {
        return Err(format!(
            "{}: the file belongs to another account (user id {owner}), and that account chose its lines. Look through it, then run: sudo chown $(id -u) {}",
            path.display(),
            path.display()
        ));
    }
    if mode & 0o7177 != 0 {
        return Err(format!(
            "{}: the file has mode {mode:04o}, and other accounts can write in it or read it, so its lines may have been changed. Look through it, then run: chmod 600 {}",
            path.display(),
            path.display()
        ));
    }
    Ok(())
}

/// Checks the folder above a folder of azci (a folder that is missing passes): it belongs to the user that runs azci, and the write
/// bits of group and others are clear, unless it carries the sticky bit (the bit that keeps an account from renaming the entries of
/// another). The folder is opened first and read from the open handle; a link to a folder is followed, because the folder it leads to is
/// the one that holds the entries. The folder stays as it is: a refusal names the folder and its mode and gives the command.
pub fn check_above(folder: &Path) -> Result<(), String> {
    #[cfg(unix)]
    {
        use std::os::unix::fs::{MetadataExt, OpenOptionsExt};
        let handle = match OpenOptions::new().read(true).custom_flags(libc::O_DIRECTORY).open(folder) {
            Ok(handle) => handle,
            Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(()),
            Err(e) => return Err(format!("{}: {e}", folder.display())),
        };
        let meta = handle.metadata().map_err(|e| format!("{}: {e}", folder.display()))?;
        // SAFETY: geteuid reads the user id of this process and always succeeds.
        let me = unsafe { libc::geteuid() };
        above_verdict(folder, meta.uid(), meta.mode() & 0o7777, me)
    }
    #[cfg(not(unix))]
    {
        let _ = folder;
        Ok(())
    }
}

/// The judgment of [`check_above`] for the owner and the mode that were read (root runs in a folder of any owner).
pub fn above_verdict(folder: &Path, owner: u32, mode: u32, me: u32) -> Result<(), String> {
    if owner != me && me != 0 {
        return Err(format!(
            "{}: the folder above the folder of AzCI belongs to another account (user id {owner}), and that account can swap the folder of AzCI for its own. Look through it, then run: sudo chown $(id -u) {}",
            folder.display(),
            folder.display()
        ));
    }
    if mode & 0o022 != 0 && mode & 0o1000 == 0 {
        return Err(format!(
            "{}: the folder above the folder of AzCI has mode {mode:04o}, and other accounts can write in it, so they can swap the folder of AzCI for their own. Look through it, then run: chmod go-w {}",
            folder.display(),
            folder.display()
        ));
    }
    Ok(())
}

#[cfg(test)]
#[path = "private_test.rs"]
mod tests;
