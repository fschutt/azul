use super::*;
use crate::unit::{Instance, Mode};

fn parsed(words: &str) -> Parsed {
    let command = crate::help::COMMANDS.iter().find(|command| command.name == "alert").unwrap();
    crate::args::parse(command, &words.split(' ').map(String::from).collect::<Vec<_>>()).unwrap()
}

#[test]
fn the_words_go_on_as_they_were_typed() {
    assert_eq!(words_of(&parsed("approve web1 --state 0123 --network main --json")), ["approve", "web1", "--state", "0123"]);
    assert_eq!(words_of(&parsed("seen --all --proxy a")), ["seen", "--all"]);
    assert_eq!(words_of(&parsed("expect web1 --file ./x --program /y --minutes 5 --network main")), ["expect", "web1", "--program", "/y", "--file", "./x", "--minutes", "5"]);
}

#[test]
fn the_unit_sees_the_processes_and_writes_its_own_folder_only() {
    let system = unit_text("/var/lib/azproxy", &Instance::new(None).unwrap());
    assert!(system.contains("ExecStart=/usr/local/bin/azproxy alert serve --root /var/lib/azproxy\n"), "{system}");
    assert!(system.contains("User=azproxy\n") && system.contains("ReadWritePaths=/var/lib/azproxy\n") && !system.contains("ProtectProc") && !system.contains("PrivateTmp"), "{system}");
    let user = unit_text("%h/.local/share/azproxy", &Instance::new(None).unwrap().in_mode(Mode::User));
    assert!(user.contains("ExecStart=%h/.local/bin/azproxy alert serve --root %h/") && !user.contains("User=") && user.contains("WantedBy=default.target"), "{user}");
}
