//! The threads of the projects. One works on the folder of this computer, one thing after the other: it opens the projects, makes tasks, saves.
//! Beside it one for each group brings its projects and its drive to the same state. The window hears of both through [`on_done`].

use std::{collections::BTreeMap, mem, sync::Arc};

use azul::{
    notification::{Notification, NotificationEventType, NotificationSound},
    prelude::*,
};
use azul_appkit::l10n::{t_args, Arg};
use azlin_tasks_core::{
    book::{Event, Made},
    exchange::{self, Ended},
    ground::{Shelf, ShelfTrouble},
    ids::ProjectId,
    sheet::Person,
    task::TaskCell,
    team::{self, lock, Group, GroupId, Groups, Held, Here, Holding, Mate, New, NotMade, NotOpen, Round, Unread},
};

use super::{acts, now_ms, words, Chance, Contact, Tab};
use crate::{state::Tasks, views::View};

/// How many files of a drive are read at the same time.
const AT_ONCE: usize = 4;
/// Every so many ticks of the app the groups that are not on show are asked: about once a minute.
const OTHERS: u32 = 12;

/// Work on the folder of this computer.
#[derive(Debug)]
pub(crate) enum Work {
    /// Who works here, in which groups; and the projects, when somebody else works here than before.
    Open,
    Make {
        project: ProjectId,
        cells: Vec<TaskCell>,
    },
    Create(New),
    Save(ProjectId),
    /// The drive of a group.
    Round(GroupId),
}

enum Answer {
    Opened {
        me: Option<Person>,
        groups: Vec<Group>,
        mates: BTreeMap<GroupId, Vec<Mate>>,
        /// `None`: the same person as before, so the projects are open already.
        projects: Option<(Holding, Vec<Unread>)>,
    },
    Made {
        project: ProjectId,
        made: Made,
        saved: Result<(), ShelfTrouble>,
    },
    Created(Result<(ProjectId, Held), NotMade>),
    Saved(ProjectId, Result<(), ShelfTrouble>),
    Round {
        group: GroupId,
        round: Result<Box<Round>, NotOpen>,
        events: Vec<(ProjectId, Event)>,
    },
}

/// What a thread starts with.
struct Start {
    groups: Arc<dyn Groups>,
    shelf: Arc<dyn Shelf>,
    holding: Holding,
    me: Option<Person>,
    work: Option<Work>,
}

/// What a thread brings back. It is taken out once.
struct Done {
    answer: Option<Answer>,
}

/// Gets the numbers of a project and saves it: what was changed is safe then, also when the drive is never reached again.
fn save(held: &Held, shelf: &dyn Shelf) -> Result<(), ShelfTrouble> {
    exchange::save(&held.book, shelf)
}

fn open(start: &Start) -> Answer {
    let me = match start.groups.here() {
        Here::Nobody => None,
        Here::Is { id, name: _ } => Some(Person::Member(id)),
    };
    let groups = if me.is_some() { start.groups.groups() } else { Vec::new() };
    let mates = groups.iter().map(|group| (group.id.clone(), start.groups.mates(&group.id))).collect();
    let projects = match &me {
        Some(person) if start.me != me => Some(team::open_all(person, &*start.shelf, &mut Chance)),
        None if start.me.is_some() => Some((Holding::new(), Vec::new())),
        Some(_) | None => None,
    };
    Answer::Opened { me, groups, mates, projects }
}

/// `None`: there is nothing to say, because what was meant is gone.
fn run(start: &Start, work: Work) -> Option<Answer> {
    let shelf = &*start.shelf;
    match work {
        Work::Open => Some(open(start)),
        Work::Make { project, cells } => {
            let held = start.holding.get(&project)?;
            let made = lock(&held.book).make(cells, now_ms(), shelf, &mut Chance);
            Some(Answer::Made { project, made, saved: save(held, shelf) })
        }
        Work::Create(new) => Some(Answer::Created(team::create(&new, start.me.as_ref()?, now_ms(), shelf, &mut Chance))),
        Work::Save(project) => Some(Answer::Saved(project, save(start.holding.get(&project)?, shelf))),
        Work::Round(group) => {
            let me = start.me.as_ref()?;
            let mut done: Option<Box<Round>> = None;
            let opened = start.groups.with_drive(&group, &mut |ground| {
                done = Some(Box::new(team::round(&group, &start.holding, ground, shelf, me, AT_ONCE, now_ms(), &mut Chance)));
            });
            let round = match (opened, done) {
                (Ok(()), Some(round)) => Ok(round),
                (Ok(()), None) => Err(NotOpen::Other("nothing was done with it".to_owned())),
                (Err(why), _) => Err(why),
            };
            let mut events = Vec::new();
            if let Ok(round) = &round {
                let of_group = start.holding.iter().filter(|(_, held)| held.group == group);
                for (id, held) in of_group.chain(&round.new) {
                    events.extend(lock(&held.book).take_events().into_iter().map(|event| (*id, event)));
                }
            }
            Some(Answer::Round { group, round, events })
        }
    }
}

extern "C" fn work_thread(mut data: RefAny, mut sender: ThreadSender, _receiver: ThreadReceiver) {
    let answer = {
        let Some(mut start) = data.downcast_mut::<Start>() else { return };
        let Some(work) = start.work.take() else { return };
        run(&start, work)
    };
    // drop: when the window is gone there is nobody to tell, and everything that was changed is in the folder
    let _ = sender.send(ThreadReceiveMsg::WriteBack(ThreadWriteBackMsg::create(on_done, RefAny::new(Done { answer }))));
}

fn spawn(info: &mut CallbackInfo, app: &RefAny, s: &Tasks, work: Work) {
    let team = &s.team;
    let start = Start {
        groups: Arc::clone(&team.groups),
        shelf: Arc::clone(&team.shelf),
        holding: team.holding.clone(),
        me: team.me.clone(),
        work: Some(work),
    };
    info.add_thread(ThreadId::unique(), Thread::create(RefAny::new(start), app.clone(), work_thread));
}

/// Starts what waits.
pub(crate) fn pump(info: &mut CallbackInfo, app: &RefAny, s: &mut Tasks) {
    if !s.team.is_working {
        let next = s.team.work.pop_front().or_else(|| s.team.saves.pop_first().map(Work::Save));
        if let Some(work) = next {
            s.team.is_working = true;
            spawn(info, app, s, work);
        }
    }
    if s.team.me.is_none() {
        s.team.due.clear();
        return;
    }
    let free: Vec<GroupId> = s.team.due.difference(&s.team.rounds).cloned().collect();
    for group in free {
        s.team.due.remove(&group);
        s.team.rounds.insert(group.clone());
        spawn(info, app, s, Work::Round(group));
    }
}

/// Looks who works here and what groups there are: at the start, and when the window gets the focus.
pub(crate) fn look(s: &mut Tasks) {
    let is_asked = s.team.work.iter().any(|work| match work {
        Work::Open => true,
        Work::Make { .. } | Work::Create(_) | Work::Save(_) | Work::Round(_) => false,
    });
    if !is_asked {
        s.team.work.push_back(Work::Open);
    }
}

/// The tick of the app: the group of the project on show is asked each time, the others once a minute.
pub(crate) fn tick(s: &mut Tasks) {
    s.team.ticks = s.team.ticks.wrapping_add(1);
    if s.team.ticks % OTHERS == 0 {
        let all: Vec<GroupId> = s.team.my_groups.iter().map(|group| group.id.clone()).collect();
        s.team.due.extend(all);
    }
    if let View::Project(id) = s.view {
        let group = s.team.group_of(id).cloned();
        s.team.due.extend(group);
    }
}

/// What came of an exchange, in words for the person. `None`: everything is there.
fn trouble_of(round: &Round) -> Option<String> {
    let of_all = round.trouble.as_ref().map(words::trouble);
    let of_one = round.exchanged.values().find_map(|exchanged| match &exchanged.ended {
        Ended::Settled | Ended::Unsettled => None,
        Ended::Stopped(why) => Some(words::trouble(why)),
    });
    let unread = round.unread.first().map(words::unread);
    of_all.or(of_one).or(unread)
}

/// Whether a round changed anything here.
fn is_news(round: &Round) -> bool {
    !round.new.is_empty() || round.exchanged.values().any(|exchanged| exchanged.read > 0 || exchanged.wrote > 0)
}

/// The answer of a thread, in the window.
extern "C" fn on_done(mut app: RefAny, mut msg: RefAny, mut info: CallbackInfo) -> Update {
    let handle = app.clone();
    let Some(answer) = msg.downcast_mut::<Done>().map(|mut done| done.answer.take()) else {
        return Update::DoNothing;
    };
    let Some(mut guard) = app.downcast_mut::<Tasks>() else {
        return Update::DoNothing;
    };
    let s = &mut *guard;
    let mut update = Update::RefreshDom;
    match answer {
        Some(Answer::Round { group, round, events }) => {
            s.team.rounds.remove(&group);
            let was_stale = mem::take(&mut s.team.is_stale);
            let mut is_new = was_stale;
            let contact = match round {
                Ok(round) => {
                    is_new |= is_news(&round);
                    let contact = trouble_of(&round).map_or(Contact::Reached, Contact::Trouble);
                    s.team.holding.extend(round.new);
                    contact
                }
                Err(why) => Contact::Trouble(words::not_open(&why)),
            };
            is_new |= s.team.contact.insert(group, contact.clone()) != Some(contact);
            if is_new {
                s.team.refresh();
                tell(&mut info, &handle, s, events);
            } else {
                update = Update::DoNothing;
            }
        }
        other => {
            s.team.is_working = false;
            match other {
                Some(answer) => take(&mut info, s, answer),
                None => update = Update::DoNothing,
            }
            s.team.refresh();
        }
    }
    pump(&mut info, &handle, s);
    crate::jobs::let_close(&mut info, s);
    update
}

/// Whether the folder took something.
fn note_saved(s: &mut Tasks, project: ProjectId, saved: Result<(), ShelfTrouble>) {
    match saved {
        Ok(()) => {
            s.team.unsaved = None;
            let group = s.team.group_of(project).cloned();
            s.team.due.extend(group);
        }
        // The next change, or the next round, tries it again.
        Err(why) => s.team.unsaved = Some(words::shelf(&why)),
    }
}

fn take(info: &mut CallbackInfo, s: &mut Tasks, answer: Answer) {
    match answer {
        Answer::Opened { me, groups, mates, projects } => {
            s.team.me = me;
            s.team.mates = mates;
            s.team.due.extend(groups.iter().map(|group| group.id.clone()));
            s.team.my_groups = groups;
            if let Some((holding, unread)) = projects {
                s.team.holding = holding;
                s.team.unsaved = unread.first().map(words::unread);
            }
            println!("AZTASKS_TEAM {} {}", s.team.my_groups.len(), s.team.holding.len());
        }
        Answer::Made { project, made, saved } => {
            match made {
                Made::Task { uid, number: _ } => {
                    s.team.picked = Some((project, uid));
                    println!("AZTASKS_TEAM_MADE {uid}");
                }
                Made::Refused(why) => s.notice = words::edit(why),
            }
            note_saved(s, project, saved);
        }
        Answer::Created(Ok((id, held))) => {
            s.team.due.insert(held.group.clone());
            s.team.holding.insert(id, held);
            acts::leave_new(info, s);
            s.show(View::Project(id));
            s.team.tab = Tab::Backlog;
            println!("AZTASKS_TEAM_PROJECT {id}");
        }
        Answer::Created(Err(why)) => s.notice = words::not_made(&why),
        Answer::Saved(project, saved) => note_saved(s, project, saved),
        // [`on_done`] takes it.
        Answer::Round { .. } => {}
    }
}

/// Tells the person who works here what others did that is meant for him.
fn tell(info: &mut CallbackInfo, app: &RefAny, s: &mut Tasks, events: Vec<(ProjectId, Event)>) {
    for (project, event) in events {
        let (uid, title) = match event {
            Event::Renumbered { task, from, to } => {
                let Some(key) = s.team.sight(project).and_then(|sight| sight.key.clone()) else { continue };
                s.notice = t_args(
                    "aztasks-team-renumbered",
                    &[("old", Arg::from(format!("{key}-{from}"))), ("new", Arg::from(format!("{key}-{to}")))],
                );
                println!("AZTASKS_TEAM_RENUMBERED {task} {from} {to}");
                continue;
            }
            Event::Assigned { task, by } => (task, t_args("aztasks-team-told-assigned", &[("name", Arg::from(s.team.name_of(project, &by)))])),
            Event::Mentioned { task, comment: _, by } => {
                (task, t_args("aztasks-team-told-mentioned", &[("name", Arg::from(s.team.name_of(project, &by)))]))
            }
        };
        if !s.settings.notifications {
            continue;
        }
        let Some(row) = s.team.row(project, uid) else { continue };
        let body = format!("{} {}", words::address(row), row.facts.title);
        let sound = if s.settings.sounds { NotificationSound::Default } else { NotificationSound::Silent };
        let link = acts::link(s, project, uid);
        info.post_notification(
            Notification::create(format!("aztasks-team-{uid}"), title)
                .with_body(body)
                .with_sound(sound)
                .with_payload(link)
                .with_callback(app.clone(), on_told),
        );
    }
}

/// A notification was pressed: the task is shown.
extern "C" fn on_told(mut data: RefAny, mut info: CallbackInfo) -> Update {
    let Some(event) = info.get_notification_event().into_option() else {
        return Update::DoNothing;
    };
    match event.kind {
        NotificationEventType::Activated => {}
        NotificationEventType::ActionInvoked | NotificationEventType::Dismissed | NotificationEventType::Failed => return Update::DoNothing,
    }
    let link = event.payload.as_str().to_string();
    crate::with_tasks(&mut data, &mut info, |_info, _app, s| acts::follow(s, &link))
}

