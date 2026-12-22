use super::*;

const DAY: i64 = 86_400;

fn case(due: i64, through: &str) -> Case {
    Case {
        checkout_id: "ck_x".into(),
        received_at: azlin_proto::units::UnixSecs::new(1_797_933_600),
        name: Some("Ada Lovelace".into()),
        way: "app".into(),
        tier: "1TB".into(),
        months: 12,
        currency: "EUR".into(),
        paid_cents: 4_990,
        value_cents: 136,
        back_cents: 4_854 - due,
        due_cents: due,
        refund_by: 1_797_933_600 + 14 * DAY,
        paid_through: through.into(),
        asked: false,
        by_hand: false,
        issued_months: 1,
    }
}

#[test]
fn the_list_says_what_goes_back_until_when_and_how() {
    let said = text(&Doc {
        withdrawals: vec![case(4_854, "stripe"), case(4_854, "cash")],
    });
    for word in [
        "48.54 EUR go back until 2027-01-05",
        "paid 49.90 EUR, kept for the used days 1.36 EUR, back so far 0.00 EUR",
        "Ada Lovelace",
        "azctl payments withdrawal-refund ck_x",
        "azctl payments cash refund <the activation code> --amount 4854",
    ] {
        assert!(said.contains(word), "{word}: {said}");
    }
    let done = text(&Doc {
        withdrawals: vec![case(0, "stripe")],
    });
    assert!(
        done.contains("nothing is due") && !done.contains("withdrawal-refund"),
        "{done}"
    );
    let asked = text(&Doc {
        withdrawals: vec![Case {
            asked: true,
            ..case(4_854, "stripe")
        }],
    });
    assert!(
        asked.contains("asked for") && !asked.contains("withdrawal-refund"),
        "never a second refund by habit: {asked}"
    );
    let failed = text(&Doc {
        withdrawals: vec![Case {
            by_hand: true,
            ..case(4_854, "stripe")
        }],
    });
    assert!(
        failed.contains("48.54 EUR on the page of stripe") && !failed.contains("withdrawal-refund"),
        "{failed}"
    );
    assert!(text(&Doc {
        withdrawals: Vec::new()
    })
    .starts_with("no withdrawal"));
}

#[test]
fn the_money_goes_back_from_the_newest_payment_first_and_never_more_than_was_paid() {
    let paid = [
        Paid {
            event: 3,
            cents: 599,
        },
        Paid {
            event: 9,
            cents: 599,
        },
    ];
    assert_eq!(
        parts(500, &paid),
        Ok(vec![Paid {
            event: 9,
            cents: 500
        }])
    );
    assert_eq!(
        parts(700, &paid),
        Ok(vec![
            Paid {
                event: 9,
                cents: 599
            },
            Paid {
                event: 3,
                cents: 101
            }
        ])
    );
    assert_eq!(parts(1_198, &paid).unwrap().len(), 2);
    assert!(parts(1_199, &paid).is_err());
    assert!(parts(1, &[]).is_err());
}
