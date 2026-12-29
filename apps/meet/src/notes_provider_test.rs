//! The notes written by a provider the person allowed: the footer says where the transcript went.

use azul_localai::{
    ask::{AiError, Flow, GenLimits, Generated, Generator},
    limits::Limits,
    summary::Source,
};

use crate::notes::{write, Writer};

const TRANSCRIPT: &str = concat!(
    r#"{"t0_us":1000000,"t1_us":4000000,"speaker":"Dana","text":"We will ship the new release on Friday after the final review."}"#,
    "\n",
    r#"{"t0_us":5000000,"t1_us":9000000,"speaker":"Sam","text":"I will send the budget to finance by Monday so they can plan."}"#,
    "\n",
);

/// A provider's engine: its version names the provider and the model, as `RemoteEngine`'s does.
struct Provider {
    fail: bool,
}

impl Generator for Provider {
    fn version(&self) -> &str {
        "remote:openai:gpt-4o-mini"
    }

    fn generate(&mut self, _s: &str, _u: &str, _l: &GenLimits, _cancel: &dyn Fn() -> bool, on_text: &mut dyn FnMut(&str) -> Flow) -> Result<Generated, AiError> {
        if self.fail {
            return Err(AiError::Backend("the provider did not accept the key".into()));
        }
        let text = "Summary: The group planned the launch.\nDecisions:\n- Ship on Friday\nAction items:\n- Sam: send the budget\nOpen questions:\nnone";
        on_text(text);
        Ok(Generated { text: text.to_string(), prompt_tokens: 10, new_tokens: 10, cut_short: false })
    }
}

fn never() -> bool {
    false
}

#[test]
fn the_footer_names_the_provider_and_says_the_transcript_was_sent() {
    let _words = crate::l10n::in_english();
    let mut engine = Provider { fail: false };
    let out = write("Launch", TRANSCRIPT, None, Writer::Provider { generator: &mut engine, name: "OpenAI" }, &Limits::DEFAULT, &never, &mut |_| {}).unwrap();
    assert_eq!(out.source, Source::Model { version: "remote:openai:gpt-4o-mini".to_string() });
    assert!(out.markdown.contains("## Summary\n\nThe group planned the launch."), "{}", out.markdown);
    assert!(
        out.markdown.trim_end().ends_with("_Written by gpt-4o-mini at OpenAI. The transcript was sent there. Check names and numbers against the transcript._"),
        "{}",
        out.markdown
    );
    assert!(!out.markdown.contains("on this device"));
}

#[test]
fn a_model_name_with_a_colon_is_whole_in_the_footer() {
    let _words = crate::l10n::in_english();
    struct Tagged;
    impl Generator for Tagged {
        fn version(&self) -> &str {
            "remote:ollama:llama3.2:latest"
        }

        fn generate(&mut self, _s: &str, _u: &str, _l: &GenLimits, _c: &dyn Fn() -> bool, on_text: &mut dyn FnMut(&str) -> Flow) -> Result<Generated, AiError> {
            on_text("Summary: x");
            Ok(Generated { text: "Summary: x".to_string(), prompt_tokens: 1, new_tokens: 1, cut_short: false })
        }
    }
    let out = write("Launch", TRANSCRIPT, None, Writer::Provider { generator: &mut Tagged, name: "Ollama" }, &Limits::DEFAULT, &never, &mut |_| {}).unwrap();
    assert!(out.markdown.contains("Written by llama3.2:latest at Ollama."), "{}", out.markdown);
}

#[test]
fn a_provider_that_fails_leaves_the_key_sentences_and_the_reason() {
    let _words = crate::l10n::in_english();
    let mut engine = Provider { fail: true };
    let out = write("Launch", TRANSCRIPT, None, Writer::Provider { generator: &mut engine, name: "OpenAI" }, &Limits::DEFAULT, &never, &mut |_| {}).unwrap();
    assert_eq!(out.source, Source::Extractive);
    assert_eq!(out.model_error, Some("ai-error-backend"));
    assert!(out.markdown.contains(&azul_appkit::l10n::t("ai-summary-footer-extractive")), "{}", out.markdown);
}

#[test]
fn the_german_footer_names_the_provider() {
    let _words = crate::l10n::speak_in(azul_appkit::args::LanguagePref::German, "de-DE");
    let mut engine = Provider { fail: false };
    let out = write("Start", TRANSCRIPT, None, Writer::Provider { generator: &mut engine, name: "OpenAI" }, &Limits::DEFAULT, &never, &mut |_| {}).unwrap();
    assert!(out.markdown.contains("OpenAI"), "{}", out.markdown);
    assert!(out.markdown.contains("gpt-4o-mini"), "{}", out.markdown);
    assert!(!out.markdown.contains("Written by"), "{}", out.markdown);
}
