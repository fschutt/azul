use azlin_orders::{
    frame,
    send::{Door, Reached},
    OsRng,
};
use azlin_root::{accounts::Still, SshdNo};

use super::*;
use crate::server_orders::server_orders_test::{framed, own, with, Answer};

const APP: &str = "ssh-ed25519 AAAAC3NzaC1lZDI1NTE5AAAAIAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA azlin-workspace";
const CLARA: &str = "ssh-ed25519 AAAAC3NzaC1lZDI1NTE5AAAAIAEBAQEBAQEBAQEBAQEBAQEBAQEBAQEBAQEBAQEBAQEB clara@laptop";
const BEN: &str = "ssh-ed25519 AAAAC3NzaC1lZDI1NTE5AAAAIAICAgICAgICAgICAgICAgICAgICAgICAgICAgICAgIC ben@home";
const NO_KEY: &str = "a line that nobody understands";

fn print(line: &str) -> KeyPrint {
    own_key(line).unwrap()
}

fn login(name: &str) -> Login {
    Login::try_from(name.to_string()).unwrap()
}

fn account(name: &str, whose: Whose, lines: &[&str]) -> accounts::Account {
    let key = |line: &&str| match own_key(line) {
        Ok(print) => Key::Is { print, about: line.replace("AAAAC3NzaC1lZDI1NTE5AAAA", "").as_str().into() },
        Err(_) => Key::Unreadable { line: (*line).into() },
    };
    accounts::Account { login: login(name), whose, keys: lines.iter().map(key).collect(), more_keys: 0, unread: Vec::new() }
}

fn quiet() -> Whose {
    Whose::Other { runs: Read::Known(BTreeSet::new()) }
}

fn busy() -> Whose {
    let of_the_server = [Runs::Unit("site.service".into()), Runs::Lingers, Runs::Program("node".into())];
    let jobs = [Runs::Job("/var/spool/cron/crontabs/deploy".into()), Runs::JobOfRoot("/etc/cron.d/site".into())];
    Whose::Other { runs: Read::Known(of_the_server.into_iter().chain(jobs).collect()) }
}

/// Root, which the app signs in as, Clara with an account of her own, and `deploy`, which runs a website and lets in both Clara and Ben.
fn all() -> Accounts {
    Accounts {
        accounts: vec![account("root", Whose::Ours, &[APP]), account("clara", quiet(), &[CLARA]), account("deploy", busy(), &[CLARA, BEN, NO_KEY])],
        sign_in: Read::Known(SignIn::KeyOnly),
        other_ways: Read::Known(BTreeSet::new()),
        connections: Read::Known(vec![connection(4800, "clara", By::Key(print(CLARA))), connection(4900, "deploy", By::NoKey), connection(5000, "ben", By::NotKnown)]),
    }
}

/// The server without the key of Clara.
fn without_clara() -> Accounts {
    let mut found = all();
    found.accounts = vec![account("root", Whose::Ours, &[APP]), account("deploy", busy(), &[BEN, NO_KEY])];
    found
}

fn connection(process: u32, login: &str, by: By) -> Connection {
    Connection { process, login: login.into(), by }
}

fn done(done: Done) -> Answer {
    Ended::Done(azlin_root::Done::Accounts(done))
}

fn no(no: No) -> Answer {
    Ended::No(azlin_root::No::Accounts(no))
}

fn ended(stays: &[Runs], stopped: &[Runs]) -> Answer {
    done(Done::Ended { stays: Read::Known(stays.iter().cloned().collect()), stopped: Read::Known(stopped.iter().cloned().collect()) })
}

fn took(still: Vec<Still>, open: Read<Vec<Connection>>) -> Answer {
    done(Done::TookKeys(TookKeys { still, open }))
}

fn look(found: Accounts) -> Result<Seen, Off> {
    with(vec![own(done(Done::Accounts(found)))], |owned, known| owned.look_at_accounts(known, APP, &mut OsRng))
}

fn take(items: &[Ref], answers: Vec<Answer>) -> Result<Taken, Off> {
    with(answers.into_iter().map(own).collect(), |owned, known| owned.take_from_accounts(known, APP, items, &mut OsRng))
}

fn let_in(answer: Answer) -> Outcome<()> {
    with(vec![own(answer)], |owned, known| owned.let_key_in(known, CLARA, APP, &mut OsRng))
}

fn words_of(result: Outcome<()>) -> (String, String) {
    let words = result.unwrap_err();
    (words.key.clone(), words.get("names").unwrap_or_default().to_string())
}

#[test]
fn a_new_key_counts_only_when_it_opens_what_the_old_one_does() {
    assert_eq!(let_in(done(Done::LetIn { not: Vec::new() })), Ok(()));
    let still = |name: &str| Still { login: login(name), file: "/x".into(), why: StillWhy::NotWritten };
    assert_eq!(words_of(let_in(done(Done::LetIn { not: vec![still("deploy")] }))), ("azworkspace-orders-key-not-everywhere".to_string(), "deploy".to_string()));
    assert_eq!(words_of(let_in(no(No::NotKept))).0, "azworkspace-access-shell-keep");
    // the answer to another question
    assert_eq!(words_of(let_in(done(Done::OwnConnection(By::Key(print(CLARA)))))).0, "azworkspace-orders-no-answer");
    // no server is asked about what is no key
    assert!(with(Vec::new(), |owned, known| owned.let_key_in(known, NO_KEY, APP, &mut OsRng)).is_err());
}

#[test]
fn only_the_word_of_the_server_says_that_a_key_signs_in() {
    let opened = |by: By| with(vec![own(done(Done::OwnConnection(by)))], |owned, known| owned.opened_by(known, CLARA, &mut OsRng));
    assert_eq!(opened(By::Key(print(CLARA))), Ok(()));
    for by in [By::Key(print(APP)), By::NoKey, By::NotKnown] {
        assert_eq!(words_of(opened(by)).0, "azworkspace-ssh-key-test-failed");
    }
}

#[test]
fn a_key_opens_only_orders_after_the_yes_of_a_new_connection() {
    let only = |answers| with(answers, |owned, known| owned.key_opens_only_orders(known, APP, &mut OsRng, &mut |_| {}));
    let made = || own(done(Done::KeyOpens(Opens::OnlyOrders)));
    assert_eq!(only(vec![made(), framed(Ended::Done(frame::Done::Kept))]), Ok(()));
    let no_way_in = || (Door::Order, Reached::NotStarted(Words::new("azworkspace-ssh-refused")));
    assert_eq!(words_of(only(std::iter::once(made()).chain((0..10).map(|_| no_way_in())).collect())).0, "azworkspace-lock-shut-out");
    for (answer, words) in [
        (no(No::NotAsRoot), "azworkspace-orders-key-not-root"),
        (no(No::OtherOptions), "azworkspace-orders-key-options"),
        // the answer to another question
        (done(Done::KeyOpens(Opens::Shell)), "azworkspace-orders-no-answer"),
    ] {
        assert_eq!(words_of(only(vec![own(answer)])).0, words);
    }
    let shell = |opens| with(vec![own(done(Done::KeyOpens(opens)))], |owned, known| owned.key_opens_a_shell(known, APP, &mut OsRng));
    assert_eq!(shell(Opens::Shell), Ok(()));
    assert_eq!(words_of(shell(Opens::OnlyOrders)).0, "azworkspace-orders-no-answer");
}

#[test]
fn an_old_key_that_stays_somewhere_is_said() {
    let out = |still: Vec<Still>| with(vec![own(took(still, Read::NotKnown))], |owned, known| owned.take_key_out(known, CLARA, APP, &mut OsRng));
    assert_eq!(out(Vec::new()), Ok(()));
    let still = Still { login: login("deploy"), file: "/x".into(), why: StillWhy::CameBack };
    assert_eq!(words_of(out(vec![still])), ("azworkspace-orders-key-stays".to_string(), "deploy".to_string()));
}

fn key(line: &str) -> Ref {
    Ref::new(RefKind::SshKey, print(line).as_str(), "")
}

fn everything(name: &str) -> Ref {
    Ref::new(RefKind::ServerAccount, name, "")
}

fn why(off: &Off) -> (&str, bool) {
    (off.why.key.as_str(), off.again)
}

fn open(taken: &Taken) -> (&str, Option<&str>) {
    let words = taken.open.as_ref().unwrap();
    (words.key.as_str(), words.get("names"))
}

#[test]
fn a_look_lists_every_line_but_the_key_of_this_computer() {
    let seen = look(all()).unwrap();
    let [clara, ben, line] = &seen.entries[..] else { panic!("{seen:?}") };
    assert_eq!((clara.item.id.as_str(), ben.item.id.as_str()), (print(CLARA).as_str(), print(BEN).as_str()));
    // one key of two accounts is one thing with two names, and both can be read
    assert!(clara.item.label.starts_with("clara, deploy: ssh-ed25519 "), "{clara:?}");
    assert!(line.item.id.starts_with("line-") && line.item.label.contains("nobody"), "{line:?}");
    assert_eq!((seen.cut, seen.passwords, seen.partial), (false, Passwords::KeysOnly, false));
    assert_eq!(seen.sessions, Sessions::Of(vec![print(CLARA).as_str().to_string(), "by-password".into(), "-".into()]));

    let [root, clara, deploy] = &seen.accounts[..] else { panic!("{seen:?}") };
    assert_eq!([root.usage, clara.usage, deploy.usage], [AccountUse::Ours, AccountUse::OnePerson, AccountUse::Shared]);
    let of = |names: &[&str]| Names::Of(names.iter().map(|name| (*name).to_string()).collect());
    let stops = Stops { services: of(&["site.service", "node"]), jobs: of(&["/var/spool/cron/crontabs/deploy"]), root_jobs: of(&["/etc/cron.d/site"]), sites: of(&[]) };
    assert_eq!((&deploy.stops, deploy.keys.len()), (&stops, 3));
}

#[test]
fn what_the_server_could_not_read_is_never_a_good_answer() {
    let mut found = all();
    found.accounts[1].unread = vec!["/home/clara/.ssh/authorized_keys2".into()];
    found.accounts[2].whose = Whose::Other { runs: Read::NotKnown };
    found.other_ways = Read::NotKnown;
    found.connections = Read::NotKnown;
    let seen = look(found.clone()).unwrap();
    assert_eq!((seen.cut, seen.passwords, seen.sessions), (true, Passwords::NotKnown, Sessions::NotKnown));
    assert_eq!(seen.outside, ["clara: /home/clara/.ssh/authorized_keys2"]);
    // her second file can hold the key of somebody else
    assert_eq!((seen.accounts[1].usage, seen.accounts[2].usage, &seen.accounts[2].stops), (AccountUse::Shared, AccountUse::Shared, &Stops::default()));

    found.sign_in = Read::Known(SignIn::Password);
    found.other_ways = Read::Known(BTreeSet::from([OtherWay::Command("/usr/bin/keys %u".into()), OtherWay::Match("Match user anna".into())]));
    found.accounts[1] = account("clara", Whose::Other { runs: Read::Known(BTreeSet::from([Runs::WebsitesNotRead])) }, &[CLARA]);
    found.accounts[2].more_keys = 1;
    let seen = look(found).unwrap();
    assert_eq!((seen.cut, seen.passwords), (true, Passwords::Taken));
    assert_eq!(seen.outside, ["AuthorizedKeysCommand /usr/bin/keys %u", "Match user anna"]);
    assert_eq!((seen.accounts[1].usage, &seen.accounts[1].stops.sites), (AccountUse::Shared, &Names::NotKnown));

    let refused = with(vec![own(no(No::Sshd(SshdNo::Broken)))], |owned, known| owned.look_at_accounts(known, APP, &mut OsRng)).unwrap_err();
    assert_eq!(why(&refused), ("azworkspace-access-shell-answer", true));
}

#[test]
fn a_person_who_leaves_goes_with_the_key_and_the_account() {
    let items = [key(CLARA), everything("clara")];
    let crontab = Runs::Job("/var/spool/cron/crontabs/clara".into());
    let ends = || ended(&[], &[crontab.clone()]);
    let answers = vec![done(Done::Accounts(all())), ends(), took(vec![], Read::Known(vec![])), ends(), done(Done::Accounts(without_clara()))];
    let taken = take(&items, answers).unwrap();
    assert_eq!((taken.gone, taken.left, taken.open, taken.back), (items.to_vec(), vec![], None, vec![]));
    let programs = Names::Of(vec!["/var/spool/cron/crontabs/clara".into()]);
    assert_eq!(taken.kept, [Aside { account: "clara".into(), programs }]);
    // only the key: no account is ended
    let answers = vec![done(Done::Accounts(all())), took(vec![], Read::Known(vec![])), done(Done::Accounts(without_clara()))];
    let taken = take(&items[..1], answers).unwrap();
    assert_eq!((taken.gone, taken.left, taken.kept), (items[..1].to_vec(), vec![], vec![]));
    // nothing to take: the server is asked all the same
    assert_eq!(take(&[], vec![done(Done::Accounts(all()))]), Ok(Taken::default()));
    // she had no account there
    let answers = vec![done(Done::Accounts(without_clara())), no(No::NoAccount), done(Done::Accounts(without_clara()))];
    assert_eq!(take(&items[1..], answers).unwrap().gone, items[1..]);
}

/// The keys go also when something of the account stays, and nobody is told that all is well.
#[test]
fn what_stays_keeps_the_step_open() {
    let items = [key(CLARA), everything("clara")];
    let after = |ending: Answer| {
        let answers = vec![done(Done::Accounts(all())), ended(&[], &[]), took(vec![], Read::Known(vec![])), ending, done(Done::Accounts(without_clara()))];
        let taken = take(&items, answers).unwrap();
        assert_eq!((&taken.gone[..], &taken.left[..]), (&items[..1], &[][..]), "the account does not count as ended");
        taken
    };
    let taken = after(ended(&[Runs::JobOfRoot("/etc/cron.d/clara".into()), Runs::Program("node".into())], &[]));
    assert_eq!(open(&taken), ("azworkspace-access-open-remains", Some("clara: /etc/cron.d/clara, clara: node")));
    assert_eq!(taken.kept, []);
    let taken = after(done(Done::Ended { stays: Read::NotKnown, stopped: Read::NotKnown }));
    assert_eq!(open(&taken), ("azworkspace-access-open-remains-unread", Some("clara")));
    assert_eq!(taken.kept, [Aside { account: "clara".into(), programs: Names::NotKnown }]);
    assert_eq!(open(&after(no(No::Runs))), ("azworkspace-access-open-remains-unread", Some("clara")));
    assert_eq!(open(&after(no(No::NotRecorded))), ("azworkspace-access-open-remains", Some("clara")));
}

/// Her editor connected again between the two orders and started a program. Until the key was gone it could.
#[test]
fn a_program_that_starts_before_the_key_is_gone_is_ended_too() {
    let items = [key(CLARA), everything("clara")];
    let site = || ended(&[], &[Runs::Unit("site.service".into())]);
    let after = |second: Answer| take(&items, vec![done(Done::Accounts(all())), site(), took(vec![], Read::Known(vec![])), second, done(Done::Accounts(without_clara()))]).unwrap();
    let taken = after(ended(&[Runs::Program("node".into())], &[Runs::Unit("site.service".into())]));
    assert_eq!((&taken.gone[..], open(&taken)), (&items[..1], ("azworkspace-access-open-remains", Some("clara: node"))));
    // the server could not look a second time: what it stopped at first can still be brought back
    let kept = [Aside { account: "clara".into(), programs: Names::Of(vec!["site.service".into()]) }];
    assert_eq!(taken.kept, kept);
    assert_eq!(after(no(No::Runs)).kept, kept);
}

#[test]
fn a_session_that_stays_open_is_no_success() {
    let clara = || connection(4800, "clara", By::Key(print(CLARA)));
    let ben = || connection(5000, "ben", By::NotKnown);
    let after = |open: Read<Vec<Connection>>| {
        let answers = vec![done(Done::Accounts(all())), took(vec![], open), done(Done::Accounts(without_clara()))];
        take(&[key(CLARA)], answers).unwrap()
    };
    let taken = after(Read::Known(vec![clara()]));
    assert_eq!((taken.gone, taken.left, taken.open), (vec![], vec![key(CLARA)], None));
    let taken = after(Read::Known(vec![ben()]));
    assert_eq!((&taken.gone[..], open(&taken)), (&[key(CLARA)][..], ("azworkspace-access-open-sessions", Some("ben (5000)"))));
    let taken = after(Read::NotKnown);
    assert_eq!((&taken.left[..], open(&taken).0), (&[key(CLARA)][..], "azworkspace-access-open-sessions-unread"));
}

#[test]
fn a_key_that_is_there_again_is_a_question_to_a_person() {
    let still = |name: &str| Still { login: login(name), file: "/x".into(), why: StillWhy::CameBack };
    // `new` was made after the first look
    let answers = vec![done(Done::Accounts(all())), took(vec![still("deploy"), still("new")], Read::Known(vec![])), done(Done::Accounts(all()))];
    let taken = take(&[key(CLARA)], answers).unwrap();
    assert_eq!((taken.gone, taken.left), (vec![], vec![key(CLARA)]));
    let back: Vec<_> = taken.back.iter().map(|account| (account.name.as_str(), account.usage, account.everything().is_some())).collect();
    assert_eq!(back, [("deploy", AccountUse::Shared, true), ("new", AccountUse::Ours, false)]);
}

#[test]
fn a_file_that_cannot_be_read_and_a_line_that_is_no_key_stay_open() {
    let mut after = without_clara();
    after.accounts[1].unread = vec!["/home/deploy/.ssh/authorized_keys2".into()];
    let answers = vec![done(Done::Accounts(all())), took(vec![], Read::Known(vec![])), done(Done::Accounts(after))];
    let taken = take(&[key(CLARA)], answers).unwrap();
    let off = &taken.stuck[0].off;
    assert_eq!((why(off), off.why.get("names")), (("azworkspace-access-shell-unread", true), Some("deploy: /home/deploy/.ssh/authorized_keys2")));
    assert_eq!((taken.gone, &taken.stuck[0].items[..]), (vec![], &[key(CLARA)][..]));
    // the settings of sshd can name other key files
    let mut after = without_clara();
    after.other_ways = Read::NotKnown;
    let answers = vec![done(Done::Accounts(all())), took(vec![], Read::Known(vec![])), done(Done::Accounts(after))];
    let taken = take(&[key(CLARA)], answers).unwrap();
    assert_eq!((&taken.gone[..], open(&taken).0), (&[key(CLARA)][..], "azworkspace-access-shell-settings"));
    // no order takes such a line out, so none is sent
    let line = look(all()).unwrap().entries.remove(2).item;
    let taken = take(&[line.clone()], vec![done(Done::Accounts(all())), done(Done::Accounts(all()))]).unwrap();
    assert_eq!((taken.gone, taken.left), (vec![], vec![line]));
}

#[test]
fn the_way_of_this_computer_into_the_server_stays() {
    let stays = |taken: &Taken| {
        let [stuck] = &taken.stuck[..] else { panic!("{taken:?}") };
        (stuck.items.clone(), stuck.off.why.key.clone(), stuck.off.again)
    };
    // no order names the own key or an account of the server, and Clara goes all the same
    let taken = take(&[key(CLARA), key(APP)], vec![done(Done::Accounts(all())), took(vec![], Read::Known(vec![])), done(Done::Accounts(without_clara()))]).unwrap();
    assert_eq!((&taken.gone, stays(&taken)), (&vec![key(CLARA)], (vec![key(APP)], "azworkspace-access-shell-own".to_string(), false)));
    let answers = vec![done(Done::Accounts(all())), ended(&[], &[]), took(vec![], Read::Known(vec![])), ended(&[], &[]), done(Done::Accounts(without_clara()))];
    let taken = take(&[key(CLARA), everything("clara"), everything("root")], answers).unwrap();
    assert_eq!((taken.gone.len(), stays(&taken)), (2, (vec![everything("root")], "azworkspace-access-shell-ours".to_string(), false)));
    // a name that is none
    let taken = take(&[everything("../x")], vec![done(Done::Accounts(all()))]).unwrap();
    assert_eq!((taken.gone.len(), stays(&taken)), (0, (vec![everything("../x")], "azworkspace-model-unknown".to_string(), false)));
    let taken = take(&[key(CLARA)], vec![done(Done::Accounts(all())), no(No::NotKept), done(Done::Accounts(all()))]).unwrap();
    assert_eq!((taken.gone.len(), stays(&taken)), (0, (vec![key(CLARA)], "azworkspace-access-shell-keep".to_string(), false)));
}

/// The server does not end one of two accounts. The other one ends, and the key goes.
#[test]
fn an_account_that_does_not_end_does_not_keep_the_next_one() {
    let items = [everything("clara"), everything("build"), key(CLARA)];
    let round = || [no(No::NotWritten), ended(&[], &[])];
    let answers = std::iter::once(done(Done::Accounts(all()))).chain(round()).chain([took(vec![], Read::Known(vec![]))]).chain(round()).chain([done(Done::Accounts(without_clara()))]);
    let taken = take(&items, answers.collect()).unwrap();
    assert_eq!((&taken.gone[..], &taken.stuck[0].items[..], taken.stuck.len()), (&items[1..], &items[..1], 1));
    assert!(taken.stuck[0].off.again, "it is tried again: {taken:?}");
}

#[test]
fn an_account_comes_back_and_what_does_not_start_is_named() {
    let back = |answer: Answer| with(vec![own(answer)], |owned, known| owned.bring_back(known, "clara", &mut OsRng));
    assert_eq!(back(done(Done::Back { stays_away: BTreeSet::new() })), Ok(vec![]));
    assert_eq!(back(done(Done::Back { stays_away: BTreeSet::from([Runs::Unit("site.service".into())]) })), Ok(vec!["site.service".to_string()]));
    // the answer to an earlier try was lost
    assert_eq!(back(no(No::NothingStopped)), Ok(vec![]));
    assert_eq!(why(&back(no(No::NotRecorded)).unwrap_err()), ("azworkspace-orders-refused", true));
    // an answer to another question
    assert_eq!(why(&back(ended(&[], &[])).unwrap_err()), ("azworkspace-orders-no-answer", true));
}
