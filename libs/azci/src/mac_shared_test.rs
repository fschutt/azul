use super::*;
use crate::mac_user::JobUser;

// as macOS 15.5 prints it
static SAID: &str = "IPC status from <running system> as of Mon Dec 28 22:54:42 CET 2026
T     ID     KEY        MODE       OWNER    GROUP  CREATOR   CGROUP LSPID LRPID
Message Queues:

T     ID     KEY        MODE       OWNER    GROUP  CREATOR   CGROUP  CPID  LPID
Shared Memory:
m 131072 0x00000000 --rw-------       me    staff       me    staff  75350      0
m  65537 0x00000000 --rw-------       me    staff _azcijob _azcijob  75623      0

T     ID     KEY        MODE       OWNER    GROUP  CREATOR   CGROUP
Semaphores:
s  65536 0x0b0f9e8f --ra-ra-ra-       me    wheel       me    wheel
";

fn shared(before: &[Place], seen: &[u32]) -> Shared {
    Shared { before: before.iter().cloned().collect(), seen: seen.iter().copied().collect(), me: "me".to_string() }
}

#[test]
fn the_list_of_the_system_is_read_whole_or_not_at_all() {
    let all = listed(SAID).unwrap();
    assert_eq!(all.iter().map(|place| (place.kind, place.maker)).collect::<Vec<_>>(), [(Kind::Memory, Some(75350)), (Kind::Memory, Some(75623)), (Kind::Semaphores, None)]);
    assert_eq!(listed("T ID\nShared Memory:\n"), Ok(Vec::new()));
    assert!(listed("m x 0 --rw me staff me staff 1 0\n").is_err() && listed("m 1 0 --rw me staff\n").is_err());
}

#[test]
fn what_the_person_made_is_never_removed() {
    let (all, person) = (listed(SAID).unwrap(), User::Person { uid: 501 });
    let whose = |shared: &Shared, lives: &[Process]| all.iter().map(|place| shared.sorted(place, &person, lives)).collect::<Vec<_>>();
    assert_eq!(whose(&shared(&all, &[75350]), &[]), [Whose::Others; 3], "it was there before, whatever number its maker had");
    assert_eq!(whose(&shared(&[], &[]), &[]), [Whose::NotKnown, Whose::Others, Whose::NotKnown]);
    assert_eq!(whose(&shared(&[], &[75350]), &[]), [Whose::Job, Whose::Others, Whose::NotKnown]);
    let now = Process { pid: 75350, uid: 501, memory: 1, state: State::Lives };
    assert_eq!(whose(&shared(&[], &[75350]), &[now])[0], Whose::NotKnown, "another program has the number by now");
}

#[test]
fn a_user_of_its_own_says_whose_it_is_also_when_it_was_given_away() {
    let separate = User::Separate(JobUser { uid: 471, place: "/private/var/azci-job".into(), temporary: Vec::new() });
    let whose: Vec<Whose> = listed(SAID).unwrap().iter().map(|place| shared(&[], &[75350]).sorted(place, &separate, &[])).collect();
    assert_eq!(whose, [Whose::Others, Whose::Job, Whose::Others]);
}
