use azlin_orders::{Ended, Left, OsRng, Unsure};

use super::*;
use crate::server_orders::server_orders_test::{own, with, Answer};

fn done(done: Done) -> Answer {
    Ended::Done(azlin_root::Done::Watch(done))
}

fn no(no: No) -> Answer {
    Ended::No(azlin_root::No::Watch(no))
}

/// A server that gives this answer to every order.
struct Says(fn() -> Done);

impl Asks for Says {
    fn watch(&self, _order: Order) -> Outcome<Done> {
        Ok((self.0)())
    }

    fn look_drive(&self) -> Outcome<Looked> {
        Ok(Looked::NoProgram)
    }
}

#[test]
fn an_order_for_the_graphs_says_what_came_of_it() {
    let given = |answer| with(vec![own(answer)], |owned, known| owned.watch(known, Order::SetTimer, &mut OsRng)).map_err(|words| words.key);
    assert_eq!(given(done(Done::TimerSet)), Ok(Done::TimerSet));
    for (answer, words) in [
        (no(No::NoProgram), "azworkspace-monitor-install-no-program"),
        (no(No::OldProgram), "azworkspace-monitor-install-old-program"),
        (no(No::NotRead), "azworkspace-orders-refused"),
        (Ended::Stopped { why: azlin_root::No::Watch(No::NotStarted), left: Left::Changed }, "azworkspace-orders-half"),
        (Ended::NotKnown(Unsure::NotSeen), "azworkspace-orders-no-answer"),
        (Ended::Done(azlin_root::Done::UpdatesOn), "azworkspace-orders-no-answer"),
    ] {
        assert_eq!(given(answer), Err(words.to_string()));
    }
}

#[test]
fn an_answer_to_another_question_is_none() {
    let host = || DnsName::try_from("mail.example.org".to_string()).unwrap();
    let set = Says(|| Done::TimerSet);
    assert_eq!(set.set_timer(), Ok(()));
    assert_eq!(set.look(Server::Mail), Err(unreadable()));
    assert_eq!(set.look_mail(host()), Err(unreadable()));
    assert_eq!(set.history(0), Err(unreadable()));
    assert_eq!(set.timer(), Err(unreadable()));
    assert_eq!(Says(|| Done::Timer(Timer::Empty)).set_timer(), Err(unreadable()));
}

#[test]
fn a_server_is_down_only_when_no_connection_came_about() {
    for (key, silent) in [
        ("azworkspace-ssh-timeout", Silent::Unreachable),
        ("azworkspace-ssh-unreachable", Silent::Unreachable),
        ("azworkspace-orders-no-answer", Silent::NoAnswer),
        ("azworkspace-orders-not-yet", Silent::NotAsked),
        ("azworkspace-orders-busy", Silent::NotAsked),
        ("azworkspace-key-store-missing", Silent::NotAsked),
    ] {
        assert_eq!(Silent::of(&Words::new(key)), silent, "{key}");
    }
}
