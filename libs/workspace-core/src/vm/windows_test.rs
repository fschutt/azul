use super::*;

const JOIN: Join<'static> = Join { network: "example.org", dial: "9c8a62b5", address: Ipv4Addr::new(203, 0, 113, 20), name: "win" };

#[test]
fn the_line_installs_azci_and_joins() {
    assert_eq!(
        JOIN.line().unwrap(),
        "irm https://ci.azlin.io/install.ps1 | iex; & \"$env:LOCALAPPDATA\\Programs\\azlin\\azci.exe\" native server --join example.org --at 9c8a62b5@203.0.113.20:7477 --name win"
    );
}

#[test]
fn nothing_that_powershell_reads_gets_into_the_line() {
    for bad in ["", "a b", "a;calc", "a$(calc)", "a`n", "a\"", "a|b", "-Force"] {
        assert!(Join { name: bad, ..JOIN }.line().is_err(), "{bad}");
        assert!(Join { network: bad, ..JOIN }.line().is_err(), "{bad}");
        assert!(Join { dial: bad, ..JOIN }.line().is_err(), "{bad}");
    }
}

#[test]
fn the_line_for_a_run_without_a_person_names_the_network() {
    assert_eq!(JOIN.line_with_id("9c8a62").unwrap(), format!("{} --id 9c8a62", JOIN.line().unwrap()));
    for bad in ["", "9c 8a", "9c;calc", "$(calc)"] {
        assert!(JOIN.line_with_id(bad).is_err(), "{bad}");
    }
}
