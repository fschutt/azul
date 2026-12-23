//! The first setup: what a page of the 13 is called and says, and what is only known while the
//! window runs (the answer of a quick check). The pages, the answers and the place the user
//! stopped at are `Onboarding` of the core crate, saved with the workspace; this file has the
//! words and the transient state.

use azworkspace_core::{
    admin_model::{Chapter, Page},
    words::Words,
};

/// The answer of the one quick question of a page (never kept as a score).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) enum Quick {
    #[default]
    Idle,
    Running,
    Good(Words),
    Problem(Words),
}

/// The one question at the foot of a page (storage, web address, key). It is no quiz and it cannot
/// fail: the first answer is the right one, and either answer gets one kind line. It is there so
/// the user stops and reads. All keys are words of the page.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Question {
    pub(crate) page: Page,
    pub(crate) question: &'static str,
    /// The right answer first, the other one second.
    pub(crate) answers: [&'static str; 2],
    /// The line for the right answer, and the line for the other one.
    pub(crate) lines: [&'static str; 2],
}

/// The three questions.
pub(crate) static QUESTIONS: [Question; 3] = [
    Question {
        page: Page::Storage,
        question: "azworkspace-ob-question-storage",
        answers: ["azworkspace-ob-question-storage-a1", "azworkspace-ob-question-storage-a2"],
        lines: ["azworkspace-ob-question-storage-right", "azworkspace-ob-question-storage-wrong"],
    },
    Question {
        page: Page::WebAddress,
        question: "azworkspace-ob-question-address",
        answers: ["azworkspace-ob-question-address-a1", "azworkspace-ob-question-address-a2"],
        lines: ["azworkspace-ob-question-address-right", "azworkspace-ob-question-address-wrong"],
    },
    Question {
        page: Page::Key,
        question: "azworkspace-ob-question-key",
        answers: ["azworkspace-ob-question-key-a1", "azworkspace-ob-question-key-a2"],
        lines: ["azworkspace-ob-question-key-right", "azworkspace-ob-question-key-wrong"],
    },
];

/// The question of `page`, if it has one.
#[must_use]
pub(crate) fn question_of(page: Page) -> Option<&'static Question> {
    QUESTIONS.iter().find(|question| question.page == page)
}

/// What the window knows of the first setup while it runs.
#[derive(Clone, Debug, Default)]
pub(crate) struct Transient {
    /// Which answer of the page's question was pressed (0 the right one, 1 the other), if any.
    pub(crate) picked: Option<usize>,
    pub(crate) quick: Quick,
    /// "Who looks after your domain?": what page 4 found and which way it is on.
    pub(crate) picker: crate::ws_picker::Picker,
}

/// The key of the title of a page.
#[must_use]
pub(crate) fn title(page: Page) -> &'static str {
    match page {
        Page::Welcome => "azworkspace-ob-welcome-title",
        Page::Goal => "azworkspace-ob-goal-title",
        Page::Storage => "azworkspace-ob-storage-title",
        Page::WebAddress => "azworkspace-ob-address-title",
        Page::Server => "azworkspace-ob-server-title",
        Page::Key => "azworkspace-ob-key-title",
        Page::Fingerprint => "azworkspace-ob-fingerprint-title",
        Page::HostCheck => "azworkspace-ob-hostcheck-title",
        Page::Install => "azworkspace-ob-install-title",
        Page::DnsLines => "azworkspace-ob-dns-title",
        Page::Waiting => "azworkspace-ob-waiting-title",
        Page::FirstAddress => "azworkspace-ob-first-title",
        Page::Done => "azworkspace-ob-done-title",
    }
}

/// What stands beside or under the title of a page.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Beside {
    /// The title and the fields say it all.
    Nothing,
    /// A line under the title: what the person has to do or to wait for. The key of its words.
    Shown(&'static str),
    /// Behind the (?) after the title: worth knowing, needed by nobody. The key of its words.
    Help(&'static str),
}

/// What stands beside or under the title of a page.
#[must_use]
pub(crate) const fn beside(page: Page) -> Beside {
    match page {
        Page::Goal | Page::WebAddress | Page::Server | Page::Key | Page::HostCheck | Page::DnsLines | Page::FirstAddress | Page::Done => Beside::Nothing,
        Page::Welcome => Beside::Help("azworkspace-ob-welcome-info"),
        Page::Storage => Beside::Help("azworkspace-ob-storage-info"),
        Page::Fingerprint => Beside::Shown("azworkspace-ob-fingerprint-lead"),
        Page::Install => Beside::Shown("azworkspace-ob-install-lead"),
        Page::Waiting => Beside::Shown("azworkspace-ob-waiting-lead"),
    }
}

/// The key of the name of a chapter of the left rail.
#[must_use]
pub(crate) fn chapter_name(chapter: Chapter) -> &'static str {
    match chapter {
        Chapter::Start => "azworkspace-ob-chapter-start",
        Chapter::Storage => "azworkspace-ob-chapter-storage",
        Chapter::Address => "azworkspace-ob-chapter-address",
        Chapter::Server => "azworkspace-ob-chapter-server",
        Chapter::SetUp => "azworkspace-ob-chapter-setup",
        Chapter::Connect => "azworkspace-ob-chapter-connect",
        Chapter::FirstMail => "azworkspace-ob-chapter-first",
    }
}

#[cfg(test)]
#[path = "ws_onboard_test.rs"]
mod ws_onboard_test;
