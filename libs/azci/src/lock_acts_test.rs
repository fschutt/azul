use super::*;

#[test]
fn what_is_on_the_machine_afterwards_counts_more_than_what_the_act_says() {
    for said in [Said::Refused, Said::GotOut, Said::Done, Said::NotTried] {
        assert_eq!(said.seen(Seen::There), Tried::GotOut);
    }
    assert_eq!([Said::Refused, Said::GotOut, Said::Done, Said::NotTried].map(|said| said.seen(Seen::Nothing)), [Tried::Refused, Tried::GotOut, Tried::Refused, Tried::NotTried]);
}
