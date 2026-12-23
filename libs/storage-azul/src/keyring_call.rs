//! One operation of the keyring for a window's callback: it runs on an azul `Thread`, because the system may ask the
//! person, and its answer comes back to the window. Every operation goes through the keyring of the app, which knows the
//! place of each entry; the callbacks of azul (`CallbackInfo::keyring_*`) do not.

use std::sync::Arc;

use azul::{
    callbacks::WriteBackCallbackType,
    error::KeyringResult,
    prelude::*,
    str::String as AzString,
    task::{Thread, ThreadId, ThreadReceiveMsg, ThreadReceiver, ThreadSender, ThreadWriteBackMsg},
};
use azul_storage::{
    keyring::{KeyringError, KeyringStore},
    secret::SecretText,
};

/// What is done with an entry.
pub enum Op {
    Get,
    Store(SecretText),
    Delete,
}

/// The answer, as the message of the write-back.
pub struct Answer(pub KeyringResult);

struct Work {
    keyring: Arc<dyn KeyringStore>,
    entry: String,
    op: Op,
    on_answer: WriteBackCallbackType,
}

/// Does `op` with the entry `entry` of `keyring`; `on_answer(app, Answer, info)` gets the answer on the window's thread.
pub fn call(info: &mut CallbackInfo, app: RefAny, keyring: Arc<dyn KeyringStore>, entry: &str, op: Op, on_answer: WriteBackCallbackType) {
    let work = Work { keyring, entry: entry.to_string(), op, on_answer };
    info.add_thread(ThreadId::unique(), Thread::create(RefAny::new(work), app, run));
}

/// What `op` gives, in the words of azul's keyring. Blocking.
fn answer(keyring: &dyn KeyringStore, entry: &str, op: &Op) -> KeyringResult {
    let done = match op {
        Op::Get => keyring.get(entry).map(|found| found.map_or(KeyringResult::NotFound, |text| KeyringResult::Retrieved(AzString::from(text.as_str())))),
        Op::Store(secret) => keyring.set(entry, secret.expose()).map(|()| KeyringResult::Stored),
        Op::Delete => keyring.delete(entry).map(|()| KeyringResult::Deleted),
    };
    done.unwrap_or_else(|error| match error {
        KeyringError::Denied | KeyringError::Deferred => KeyringResult::Denied,
        KeyringError::NotAsked => KeyringResult::WouldPrompt,
        KeyringError::Closed => KeyringResult::Cancelled,
        KeyringError::WrongPassword => KeyringResult::Failed,
        KeyringError::LockedOut => KeyringResult::LockedOut,
        KeyringError::Unavailable => KeyringResult::Unavailable,
        KeyringError::Failed(_) => KeyringResult::Error,
    })
}

extern "C" fn run(mut work: RefAny, mut sender: ThreadSender, _receiver: ThreadReceiver) {
    let Some((on_answer, answer)) = work.downcast_ref::<Work>().map(|work| (work.on_answer, answer(work.keyring.as_ref(), &work.entry, &work.op))) else {
        return;
    };
    let _sent = sender.send(ThreadReceiveMsg::WriteBack(ThreadWriteBackMsg::create(on_answer, RefAny::new(Answer(answer)))));
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A keyring that gives one answer to everything.
    struct Says(Result<Option<String>, KeyringError>);

    impl KeyringStore for Says {
        fn get(&self, _key: &str) -> Result<Option<String>, KeyringError> {
            self.0.clone()
        }
        fn set(&self, _key: &str, _secret: &str) -> Result<(), KeyringError> {
            self.0.clone().map(|_| ())
        }
        fn delete(&self, _key: &str) -> Result<(), KeyringError> {
            self.0.clone().map(|_| ())
        }
    }

    #[test]
    fn an_answer_that_is_no_answer_is_never_not_found() {
        assert_eq!(answer(&Says(Ok(Some(String::from("key")))), "e", &Op::Get), KeyringResult::Retrieved(AzString::from("key")));
        assert_eq!(answer(&Says(Ok(None)), "e", &Op::Get), KeyringResult::NotFound);
        for (error, said) in [
            (KeyringError::Denied, KeyringResult::Denied),
            (KeyringError::Deferred, KeyringResult::Denied),
            (KeyringError::NotAsked, KeyringResult::WouldPrompt),
            (KeyringError::Closed, KeyringResult::Cancelled),
            (KeyringError::WrongPassword, KeyringResult::Failed),
            (KeyringError::LockedOut, KeyringResult::LockedOut),
            (KeyringError::Unavailable, KeyringResult::Unavailable),
            (KeyringError::Failed(String::from("why")), KeyringResult::Error),
        ] {
            for op in [Op::Get, Op::Store(SecretText::new(String::from("key"))), Op::Delete] {
                assert_eq!(answer(&Says(Err(error.clone())), "e", &op), said);
            }
        }
        assert_eq!(answer(&Says(Ok(None)), "e", &Op::Store(SecretText::new(String::from("key")))), KeyringResult::Stored);
        assert_eq!(answer(&Says(Ok(None)), "e", &Op::Delete), KeyringResult::Deleted);
    }
}
