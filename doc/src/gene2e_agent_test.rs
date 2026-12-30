use super::AgentTools;

fn after<'a>(arguments: &'a [&'a str], name: &str) -> Option<&'a str> {
    let at = arguments.iter().position(|a| *a == name)?;
    arguments.get(at + 1).copied()
}

#[test]
fn an_agent_that_only_answers_has_no_tool() {
    let arguments = AgentTools::None.arguments();
    assert_eq!(after(arguments, "--tools"), Some(""));
    assert!(arguments.contains(&"--strict-mcp-config"));
}

#[test]
fn no_agent_starts_with_every_right() {
    for tools in [AgentTools::None, AgentTools::RunsScenarios] {
        let arguments = tools.arguments();
        assert!(!arguments.contains(&"bypassPermissions"), "{tools:?}");
        assert!(!arguments.contains(&"--dangerously-skip-permissions"), "{tools:?}");
    }
    let allowed = after(AgentTools::RunsScenarios.arguments(), "--allowedTools");
    assert_eq!(allowed, Some("Bash(./target/release/azul-doc e2e *)"));
}
