//! What a connection tells while it goes on, and how it can end. Every end is a case of its own, so that the window can say what the person can do.

use crate::{
    script::NoJob,
    tls::{Certificate, Exchange},
};

/// What was asked of the server to start the script.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Way {
    /// Windows+R, and the line in the box "Run".
    RunBox,
    /// The line typed into the console that a server without a desktop shows.
    Console,
}

/// What became of the new password.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[must_use]
pub enum NewPassword {
    /// The account has it.
    Done,
    /// Windows did not take it, and the old one is still good.
    Refused,
}

/// What happens, in the order in which it happens.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Event {
    /// The user and the password are right, and the server has proved that the certificate is its own.
    SignedIn(Exchange),
    /// The server shows a desktop and has taken our folder.
    Desktop,
    /// The line is being typed.
    Trying(Way),
    /// The script runs.
    Started,
    /// Windows asks for the rights of the administrator, and the client says yes.
    Asking,
    NewPassword(NewPassword),
    /// The line of the job runs.
    Running,
    /// The line of the job printed this.
    Said(String),
}

/// How far the connection was.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum At {
    /// The first message.
    Greeting,
    /// The TLS handshake, where the certificate comes.
    Certificate,
    SigningIn,
    /// After the sign-in, until the desktop is there.
    Desktop,
    /// The line is typed, and the script has not said anything yet.
    Starting,
    /// Windows asked for the rights of the administrator.
    Consent,
    Running,
    /// The script is over, and the server signs the session out.
    Leaving,
}

/// Why Windows let nobody in.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[must_use]
pub enum Refusal {
    /// Wrong user or wrong password: Windows does not say which.
    Password,
    /// The password has to be changed first, which the sign-in for a program cannot do.
    PasswordExpired,
    Locked,
    Disabled,
    /// The account is good and may not come in this way, at this hour or from this machine.
    NotAllowed,
    /// Another code of Windows.
    Other(u32),
}

/// A limit that the server went over.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TooMuch {
    /// One message.
    Message,
    /// All bytes of the connection.
    Received,
    /// The answers that the server asks for and does not take.
    Waiting,
    /// The answer of the script.
    Answer,
    Picture { width: u16, height: u16 },
    /// The picture was started anew too often.
    Restarts,
}

/// Why a connection ended without a result.
#[derive(Clone, Debug, PartialEq, Eq)]
#[must_use]
pub enum Why {
    /// The host is no name and no address.
    Host,
    Job(NoJob),
    /// No connection to the address, in the words of the system.
    Connect(std::io::ErrorKind),
    /// The person stopped it.
    Cancelled,
    /// The time for this step is over.
    NoAnswer,
    /// The server ended the connection.
    Closed,
    /// The other side does not speak remote desktop, or a message is damaged. The text names the part that found it.
    Damaged(&'static str),
    /// The server lets people in without asking for the password first (no "Network Level Authentication"). The password would go to a machine that has not
    /// proved anything, so it is not sent.
    NoNetworkSignIn,
    /// The server wants another way to sign in that this program does not have, for example a smart card or an account of Microsoft Entra.
    OtherSignIn,
    /// The sign-in of the server is from before the mend of March 2018 (CVE-2018-0886): somebody on the way could use it.
    OldSignIn,
    /// The certificate cannot be read.
    BadCertificate,
    /// The server showed another certificate than the one that was agreed.
    OtherCertificate(Certificate),
    /// The TLS handshake failed for another reason.
    Tls,
    Refused(Refusal),
    /// The machine at the other end does not hold the certificate together with the password: somebody stands between.
    SomebodyBetween,
    /// The server sends us to another machine, as a farm of servers does.
    Redirected,
    TooMuch(TooMuch),
    /// The server takes no keys as characters.
    NoKeys,
    /// The server does not take folders of clients. A policy can forbid it.
    NoFolder,
    /// The line was typed, and the script did not start.
    NotStarted,
    /// The question for the rights of the administrator was answered with no, by Windows or by a person there.
    ConsentRefused,
    /// The account is no administrator.
    NotAdministrator,
    /// The line took longer than it may, and the server ended it.
    Late,
    /// The script on the server failed; the last text of it says why.
    ScriptFailed,
}

/// The screen of the server when a step did not come: what a person would see there.
#[derive(Clone, PartialEq, Eq)]
pub struct Picture {
    pub width: u16,
    pub height: u16,
    /// Red, green, blue and one byte without a meaning for each point, from the top left.
    pub rgbx: Vec<u8>,
}

impl std::fmt::Debug for Picture {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "Picture({} x {})", self.width, self.height)
    }
}

impl Picture {
    /// The picture as a file that every system shows (BMP).
    #[must_use]
    pub fn bmp(&self) -> Vec<u8> {
        const HEAD: u32 = 14 + 40;
        let size = (u32::from(self.width) * u32::from(self.height)).saturating_mul(4);
        let mut file = Vec::with_capacity(self.rgbx.len() + 64);
        file.extend_from_slice(b"BM");
        file.extend_from_slice(&HEAD.saturating_add(size).to_le_bytes());
        file.extend_from_slice(&[0; 4]);
        file.extend_from_slice(&HEAD.to_le_bytes());
        file.extend_from_slice(&40u32.to_le_bytes());
        file.extend_from_slice(&i32::from(self.width).to_le_bytes());
        // a height below zero says that the first row is the top one
        file.extend_from_slice(&(-i32::from(self.height)).to_le_bytes());
        file.extend_from_slice(&1u16.to_le_bytes());
        file.extend_from_slice(&32u16.to_le_bytes());
        file.extend_from_slice(&0u32.to_le_bytes());
        file.extend_from_slice(&size.to_le_bytes());
        file.extend_from_slice(&[0; 16]);
        for point in self.rgbx.chunks_exact(4) {
            file.extend_from_slice(&[point[2], point[1], point[0], 0xff]);
        }
        file
    }
}

/// A connection that ended without a result.
#[derive(Clone, Debug, PartialEq, Eq)]
#[must_use]
pub struct Stop {
    pub at: At,
    pub why: Why,
    /// Only after the sign-in.
    pub picture: Option<Picture>,
}

/// The certificate of a server that a person has not said yes to yet.
#[derive(Clone, Debug, PartialEq, Eq)]
#[must_use]
pub struct Look {
    pub certificate: Certificate,
    pub exchange: Exchange,
}

/// How a connection ended.
#[derive(Clone, Debug, PartialEq, Eq)]
#[must_use]
pub enum End {
    Looked(Look),
    /// The line of the job ended with this exit code. 101: no program of it ran.
    Ran(i32),
    Stopped(Stop),
}
