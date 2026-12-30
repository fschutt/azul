//! A password through PAM. The library is opened when it is needed: AzWorkspace also starts on a computer without it.

use std::{
    ffi::{c_char, c_int, c_void, CStr, CString},
    path::Path,
    ptr,
};

use zeroize::Zeroizing;

use super::{signs, Cause, Checked, More, MOST_BYTES};

const SUCCESS: c_int = 0;
const AUTH_ERR: c_int = 7;
const MAXTRIES: c_int = 11;
const CONV_ERR: c_int = 19;
const PERM_DENIED: c_int = 6;
const ITEM_USER: c_int = 2;
const PROMPT_ECHO_OFF: c_int = 1;
const PROMPT_ECHO_ON: c_int = 2;
const ERROR_MSG: c_int = 3;
const TEXT_INFO: c_int = 4;
/// The most messages of one call.
const MOST_MESSAGES: c_int = 32;
/// The most questions after the one for the password, and the most letters of each that somebody reads.
pub(super) const MOST_MORE: usize = 8;
const MOST_LETTERS: usize = 200;
/// Nothing is printed, and an account without a password is not let in by that.
const FLAGS: c_int = 0x8000 | 0x0001;

/// The rules that ask for the password of an account, the ones of the distributions first. PAM takes the rules `other` for a name it does not
/// know, so only a name that has a file is used.
static SERVICES: [&CStr; 5] = [c"password-auth", c"common-auth", c"system-auth", c"base-auth", c"login"];
static FOLDERS: [&str; 3] = ["/etc/pam.d", "/usr/etc/pam.d", "/usr/lib/pam.d"];

#[repr(C)]
pub(super) struct Message {
    pub(super) style: c_int,
    pub(super) text: *const c_char,
}

#[repr(C)]
pub(super) struct Response {
    pub(super) text: *mut c_char,
    pub(super) code: c_int,
}

type Converse = extern "C" fn(c_int, *const *const Message, *mut *mut Response, *mut c_void) -> c_int;

#[repr(C)]
struct Conversation {
    converse: Converse,
    data: *mut c_void,
}

/// PAM's functions.
pub(super) struct Pam {
    start: unsafe extern "C" fn(*const c_char, *const c_char, *const Conversation, *mut *mut c_void) -> c_int,
    authenticate: unsafe extern "C" fn(*mut c_void, c_int) -> c_int,
    get_item: unsafe extern "C" fn(*const c_void, c_int, *mut *const c_void) -> c_int,
    end: unsafe extern "C" fn(*mut c_void, c_int) -> c_int,
}

impl Pam {
    /// The library stays open: its modules are not made to be closed.
    pub(super) fn open() -> Option<Pam> {
        // SAFETY: both strings end with a zero.
        let library = unsafe { libc::dlopen(c"libpam.so.0".as_ptr(), libc::RTLD_NOW | libc::RTLD_LOCAL) };
        if library.is_null() {
            return None;
        }
        let find = |name: &CStr| {
            // SAFETY: the library is open and the name ends with a zero.
            let found = unsafe { libc::dlsym(library, name.as_ptr()) };
            (!found.is_null()).then_some(found)
        };
        let (start, authenticate, get_item, end) = (find(c"pam_start")?, find(c"pam_authenticate")?, find(c"pam_get_item")?, find(c"pam_end")?);
        // SAFETY: the functions of Linux-PAM have these signatures (security/pam_appl.h).
        unsafe {
            Some(Pam {
                start: std::mem::transmute::<*mut c_void, unsafe extern "C" fn(*const c_char, *const c_char, *const Conversation, *mut *mut c_void) -> c_int>(start),
                authenticate: std::mem::transmute::<*mut c_void, unsafe extern "C" fn(*mut c_void, c_int) -> c_int>(authenticate),
                get_item: std::mem::transmute::<*mut c_void, unsafe extern "C" fn(*const c_void, c_int, *mut *const c_void) -> c_int>(get_item),
                end: std::mem::transmute::<*mut c_void, unsafe extern "C" fn(*mut c_void, c_int) -> c_int>(end),
            })
        }
    }
}

/// The rules that this computer checks a password with.
pub(super) fn service() -> Option<&'static CStr> {
    let has = |name: &CStr| name.to_str().is_ok_and(|name| FOLDERS.iter().any(|folder| Path::new(folder).join(name).is_file()));
    SERVICES.into_iter().find(|name| has(name))
}

/// PAM reads the password of an account through a helper with more rights than this program. A sandbox takes them from it, and then every
/// password would be a wrong one.
pub(super) fn may_look_up() -> bool {
    // SAFETY: no pointers.
    let (is_held, user) = unsafe { (libc::prctl(libc::PR_GET_NO_NEW_PRIVS, 0, 0, 0, 0), libc::geteuid()) };
    is_held != 1 || user == 0
}

/// The name of the account that runs this program, by its number: what the environment says counts for nothing.
fn who() -> Option<CString> {
    let mut room = vec![0 as c_char; 1024];
    loop {
        // SAFETY: a struct of numbers and pointers.
        let mut entry: libc::passwd = unsafe { std::mem::zeroed() };
        let mut found: *mut libc::passwd = ptr::null_mut();
        // SAFETY: the pointers are to locals that live as long as the call, and the length is the one of the room.
        let code = unsafe { libc::getpwuid_r(libc::getuid(), &mut entry, room.as_mut_ptr(), room.len(), &mut found) };
        if code == libc::ERANGE && room.len() < 1 << 20 {
            room.resize(room.len() * 2, 0);
            continue;
        }
        if code != 0 || found.is_null() || entry.pw_name.is_null() {
            return None;
        }
        // SAFETY: the name points into the room, which is still there, and ends with a zero.
        let name = unsafe { CStr::from_ptr(entry.pw_name) };
        return (!name.is_empty()).then(|| name.to_owned());
    }
}

/// What PAM asked for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Heard {
    Nothing,
    /// The password.
    Password,
    /// Something that nobody answered.
    More,
}

/// What the answers to PAM are made of.
pub(super) struct Talk<'a> {
    /// Ends with a zero.
    pub(super) password: &'a [u8],
    pub(super) heard: Heard,
    pub(super) more: More<'a>,
    /// How many questions the person got through `more`.
    pub(super) asked: usize,
}

impl Talk<'_> {
    /// What the person says to a question that is not the one for the password. The answer ends with a zero, as the password does.
    fn further(&mut self, text: *const c_char) -> Option<Zeroizing<Vec<u8>>> {
        if self.heard == Heard::More || self.asked == MOST_MORE || text.is_null() {
            return None;
        }
        self.asked += 1;
        // SAFETY: the text of a message ends with a zero.
        let question = unsafe { CStr::from_ptr(text) }.to_string_lossy();
        let question: String = signs::seen(question.trim()).take(MOST_LETTERS).collect();
        let answer = (self.more)(&question).filter(|answer| answer.len() <= MOST_BYTES && !answer.as_bytes().contains(&0))?;
        Some(ended(&answer))
    }
}

/// The bytes of `text` and a zero.
fn ended(text: &str) -> Zeroizing<Vec<u8>> {
    let mut bytes = Zeroizing::new(Vec::with_capacity(text.len() + 1));
    bytes.extend_from_slice(text.as_bytes());
    bytes.push(0);
    bytes
}

/// PAM's questions. The first one that hides what is typed gets the password. Every other one goes to the person, and the check ends when nobody
/// answers it.
pub(super) extern "C" fn converse(count: c_int, messages: *const *const Message, answers: *mut *mut Response, data: *mut c_void) -> c_int {
    if count <= 0 || count > MOST_MESSAGES || messages.is_null() || answers.is_null() || data.is_null() {
        return CONV_ERR;
    }
    let count = count.unsigned_abs() as usize;
    // SAFETY: `data` is the `Talk` of `check`, which waits in the call that calls this one.
    let talk = unsafe { &mut *data.cast::<Talk<'_>>() };
    let mut texts = Vec::with_capacity(count);
    for at in 0..count {
        // SAFETY: Linux-PAM hands over `count` pointers to messages.
        let (style, text) = unsafe {
            let message = *messages.add(at);
            if message.is_null() {
                return CONV_ERR;
            }
            ((*message).style, (*message).text)
        };
        texts.push(match style {
            TEXT_INFO | ERROR_MSG => None,
            PROMPT_ECHO_OFF if talk.heard == Heard::Nothing => {
                talk.heard = Heard::Password;
                Some(Zeroizing::new(talk.password.to_vec()))
            }
            // the code of another device, or a second password: never the first one again
            PROMPT_ECHO_OFF | PROMPT_ECHO_ON => match talk.further(text) {
                Some(answer) => Some(answer),
                None => {
                    talk.heard = Heard::More;
                    return CONV_ERR;
                }
            },
            _ => {
                talk.heard = Heard::More;
                return CONV_ERR;
            }
        });
    }
    // SAFETY: PAM frees all of it with `free`. The room is zeroed: no text for the messages that want none.
    unsafe {
        let room = libc::calloc(count, std::mem::size_of::<Response>()).cast::<Response>();
        if room.is_null() {
            return CONV_ERR;
        }
        for (at, text) in texts.iter().enumerate() {
            let Some(text) = text else { continue };
            let copy = libc::malloc(text.len()).cast::<u8>();
            if copy.is_null() {
                (0..at).for_each(|before| libc::free((*room.add(before)).text.cast()));
                libc::free(room.cast());
                return CONV_ERR;
            }
            ptr::copy_nonoverlapping(text.as_ptr(), copy, text.len());
            (*room.add(at)).text = copy.cast();
        }
        *answers = room;
    }
    SUCCESS
}

/// What PAM's number means after it asked for `heard`.
pub(super) const fn meaning(code: c_int, heard: Heard) -> Checked {
    match (code, heard) {
        (_, Heard::More) => Checked::NotChecked(Cause::AskedForMore),
        (MAXTRIES, _) => Checked::LockedOut,
        (_, Heard::Nothing) => Checked::NotChecked(Cause::NotAskedForIt),
        (SUCCESS, Heard::Password) => Checked::Right,
        (AUTH_ERR | PERM_DENIED, Heard::Password) => Checked::Wrong,
        (code, Heard::Password) => Checked::NotChecked(Cause::Failed(code)),
    }
}

/// Asks PAM whether `password` is the one of the account that runs this program. `more` puts its other questions to the person.
pub(super) fn check(password: &Zeroizing<String>, more: More<'_>) -> Checked {
    // an account without a password is not proven by typing nothing
    if password.is_empty() || password.len() > MOST_BYTES || password.as_bytes().contains(&0) {
        return Checked::Wrong;
    }
    let (Some(service), true, Some(pam)) = (service(), may_look_up(), Pam::open()) else { return Checked::NotChecked(Cause::NoWay) };
    let Some(name) = who() else { return Checked::NotChecked(Cause::NoName) };
    let typed = ended(password);
    let mut talk = Talk { password: &typed, heard: Heard::Nothing, more, asked: 0 };
    let conversation = Conversation { converse, data: ptr::from_mut(&mut talk).cast() };
    let mut handle: *mut c_void = ptr::null_mut();
    // SAFETY: the strings end with a zero, and the conversation and its data live until `pam_end`.
    let (code, is_his) = unsafe {
        let code = (pam.start)(service.as_ptr(), name.as_ptr(), &conversation, &mut handle);
        if code != SUCCESS || handle.is_null() {
            return Checked::NotChecked(Cause::Failed(code));
        }
        let code = (pam.authenticate)(handle, FLAGS);
        // the rules may put another account in the place of the one that was asked about
        let mut user: *const c_void = ptr::null();
        let is_his = (pam.get_item)(handle, ITEM_USER, &mut user) == SUCCESS && !user.is_null() && CStr::from_ptr(user.cast()) == name.as_c_str();
        (pam.end)(handle, code);
        (code, is_his)
    };
    match meaning(code, talk.heard) {
        Checked::Right if !is_his => Checked::NotChecked(Cause::OtherAccount),
        checked => checked,
    }
}

#[cfg(test)]
#[path = "pam_test.rs"]
mod tests;
