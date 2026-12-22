//! The payment preflight against a stand-in that answers as Stripe does for a key: allowed, not allowed, unknown. No
//! provider is called; `the_preflight_against_the_payment_sandbox` asks the sandbox in this process.

use std::collections::BTreeMap;
use std::sync::Mutex;

use azlin_token::providers::{BoxFut, Reply};

use super::*;

/// Stripe for one key: the paths it refuses, and the status it gives for the rest.
struct FakeStripe {
    refused: Vec<&'static str>,
    unknown: bool,
    asked: Mutex<Vec<(String, String, bool)>>,
}

impl FakeStripe {
    fn refusing(refused: &[&'static str]) -> FakeStripe {
        FakeStripe {
            refused: refused.to_vec(),
            unknown: false,
            asked: Mutex::default(),
        }
    }
}

impl Http for FakeStripe {
    fn send<'a>(&'a self, req: HttpRequest<'a>) -> BoxFut<'a, Result<Reply, String>> {
        assert_eq!(req.bearer, Some("rk_test_x"));
        self.asked
            .lock()
            .unwrap()
            .push((req.method.into(), req.url.into(), req.body.is_some()));
        let status = if self.unknown {
            401
        } else if self.refused.iter().any(|p| req.url.contains(p)) {
            403
        } else if req.method == "GET" {
            200
        } else if req.method == "DELETE" {
            404
        } else {
            400
        };
        Box::pin(async move {
            Ok(Reply {
                status,
                headers: vec![],
                body: b"{}".to_vec(),
            })
        })
    }
}

fn setup() -> Setup {
    Setup {
        live: false,
        api: "https://api.stripe.com".into(),
        key: "rk_test_x".into(),
        public: Some("pk_test_y".into()),
        webhook_secret: true,
    }
}

fn state(lines: &[Line], what: &str) -> State {
    lines
        .iter()
        .find(|l| l.what == what)
        .unwrap_or_else(|| panic!("{what}: {lines:?}"))
        .state
}

#[tokio::test]
async fn a_key_with_exactly_its_rights_is_ready_and_each_missing_one_is_named() {
    let http = FakeStripe::refusing(&["/payouts", "/balance"]);
    let lines = key_lines(&http, &setup()).await;
    assert!(
        ready(&lines) && lines.iter().all(|l| l.state == State::Ok),
        "{lines:?}"
    );
    // a question changes nothing: no body, and what it would delete does not exist
    for (method, url, body) in http.asked.lock().unwrap().iter() {
        assert!(
            !body && (method != "DELETE" || url.ends_with("azctl_asks_whether_it_may")),
            "{method} {url}"
        );
    }
    for (right, _, path) in NEEDS {
        let bare: &'static str = path.split('?').next().unwrap();
        let lines = key_lines(
            &FakeStripe::refusing(&[bare, "/payouts", "/balance"]),
            &setup(),
        )
        .await;
        assert_eq!(state(&lines, right), State::Fix, "{right}");
        assert!(!ready(&lines));
    }
    // more than it needs: said, and no reason to stop
    let lines = key_lines(&FakeStripe::refusing(&[]), &setup()).await;
    assert_eq!(
        (state(&lines, "Payouts: Write"), ready(&lines)),
        (State::Better, true)
    );
}

#[tokio::test]
async fn a_key_of_the_wrong_kind_is_not_even_asked_about() {
    let http = FakeStripe::refusing(&[]);
    for (key, live, word) in [
        ("rk_live_x", false, "live key"),
        ("rk_test_x", true, "test key"),
        ("whsec_x", false, "none of Stripe's"),
        ("", false, "none"),
    ] {
        let lines = key_lines(
            &http,
            &Setup {
                key: key.into(),
                live,
                ..setup()
            },
        )
        .await;
        assert_eq!(lines.len(), 1);
        assert!(
            lines[0].state == State::Fix && lines[0].say.contains(word),
            "{lines:?}"
        );
    }
    assert!(http.asked.lock().unwrap().is_empty());
    let rolled = FakeStripe {
        unknown: true,
        ..FakeStripe::refusing(&[])
    };
    let lines = key_lines(&rolled, &setup()).await;
    assert!(lines.last().unwrap().say.contains("does not know this key") && !ready(&lines));
    assert_eq!(rolled.asked.lock().unwrap().len(), 1, "asked once");
}

#[test]
fn the_events_are_judged_by_what_their_absence_does() {
    let with = |enabled: &[&str]| EndpointEvents {
        url: "https://pay.example/v1/webhook/stripe".into(),
        enabled: enabled.iter().map(|e| (*e).to_string()).collect(),
        ..EndpointEvents::default()
    };
    assert!(event_lines(&with(&["*"]))
        .iter()
        .all(|l| l.state == State::Ok));
    assert!(event_lines(&with(&EVENTS))
        .iter()
        .all(|l| l.state == State::Ok));
    let older: Vec<&str> = EVENTS
        .iter()
        .copied()
        .filter(|e| !EVENTS_OF_THE_BANK_STEP.contains(e))
        .collect();
    assert_eq!(state(&event_lines(&with(&older)), "events"), State::Better);
    for gone in &older {
        let rest: Vec<&str> = EVENTS.iter().copied().filter(|e| e != gone).collect();
        let lines = event_lines(&with(&rest));
        assert!(
            !ready(&lines) && lines.iter().any(|l| l.say.contains(gone)),
            "{gone}"
        );
    }
    let nowhere = EndpointEvents {
        problem: Some("no enabled endpoint".into()),
        ..EndpointEvents::default()
    };
    assert!(!ready(&event_lines(&nowhere)));
    // the three that undo a booking are among them
    assert!(paysetup::STRIPE_REQUIRED_EVENTS
        .iter()
        .all(|e| EVENTS.contains(e)));
}

#[test]
fn the_settings_are_judged_one_by_one() {
    let ist = BTreeMap::from([("taxation".to_string(), "ist".to_string())]);
    assert!(ready(&setting_lines(&setup(), &ist)));
    for bad in [
        Setup {
            public: None,
            ..setup()
        },
        Setup {
            public: Some("pk_live_y".into()),
            ..setup()
        },
        Setup {
            public: Some("rk_test_y".into()),
            ..setup()
        },
        Setup {
            webhook_secret: false,
            ..setup()
        },
    ] {
        assert!(!ready(&setting_lines(&bad, &ist)));
    }
    assert!(!ready(&setting_lines(&setup(), &BTreeMap::new())));
    assert!(!ready(&[]), "nothing looked at is not ready");
}

#[test]
fn the_owner_gets_ten_steps_with_one_command_each_and_no_secret_on_a_command_line() {
    for (env, live) in [("trial", false), ("live", true)] {
        let steps = owner_steps(env, live);
        assert_eq!(steps.len(), 10);
        for step in &steps {
            assert!(
                step.command.starts_with("azctl ") && !step.command.contains('\n'),
                "{}",
                step.command
            );
            if step.command.starts_with("azctl secrets set") {
                assert!(
                    step.command.ends_with(" -"),
                    "read from standard input: {}",
                    step.command
                );
            }
        }
        let said = text(&Doc {
            env: env.into(),
            ready: false,
            lines: vec![line("key", State::Fix, "none")],
            steps,
        });
        assert!(said.contains("FIX     key: none") && said.contains("10. "));
    }
}
