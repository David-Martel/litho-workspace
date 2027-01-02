use super::*;
use crate::cli::Args;
use clap::Parser;

// Protects: malformed responses that may contain confidential project material.
// Detects: leaking generated text into user-facing errors or their diagnostic chains.
// Needs: synthetic valid and malformed responses, without an authenticated session.
// Breadcrumb: crates/litho-generator/src/llm/client/codex_provider.rs, parse_json_response
#[test]
fn codex_errors_omit_response_text() {
    use super::codex_provider::parse_json_response;
    assert_eq!(parse_json_response("true").unwrap(), true);
    let err = parse_json_response("private output sentinel").unwrap_err();
    assert!(err.to_string().contains("[CodexRs]"));
    assert!(!format!("{err:#}").contains("private output sentinel"));
}

// Protects: executable choice when the generator discovers a project's provider settings.
// Detects: a project selecting an arbitrary executable without a trusted configuration path.
// Needs: one local project file, with no executable installed or launched.
// Breadcrumb: crates/litho-generator/src/cli.rs, Args::into_config
#[test]
fn codex_executable_requires_trusted_config() {
    let project = tempfile::tempdir().unwrap();
    let file = project.path().join("litho.toml");
    std::fs::write(
        &file,
        "[llm]\nprovider = 'codexrs'\ncodex_binary_path = 'project-command'",
    )
    .unwrap();
    let mut args = vec![
        "litho-generator",
        "--project-path",
        project.path().to_str().unwrap(),
    ];
    let discovered = Args::try_parse_from(&args).unwrap().into_config();
    assert!(discovered.llm.codex_binary_path.is_none());
    args.extend(["--config", file.to_str().unwrap()]);
    let trusted = Args::try_parse_from(args).unwrap().into_config();
    assert_eq!(
        trusted.llm.codex_binary_path.as_deref(),
        Some("project-command")
    );
}

// Protects: local generation when either a default or a project supplies provider settings.
// Detects: implicit fallback, stale config consent and a CLI flag that never enables fallback.
// Needs: a writable project directory without network access or a Codex installation.
// Breadcrumb: crates/litho-generator/src/cli.rs, Args::into_config
#[test]
fn codex_fallback_requires_operator_consent() {
    assert!(!Config::default().llm.codex_as_fallback);
    for input in ["", "[llm]", "[llm]\ncodex_as_fallback = true"] {
        assert!(
            !toml::from_str::<Config>(input)
                .unwrap()
                .llm
                .codex_as_fallback
        );
    }
    let project = tempfile::tempdir().unwrap();
    std::fs::write(
        project.path().join("litho.toml"),
        "[llm]\nprovider = 'ollama'\ncodex_as_fallback = true\ncodex_binary_path = 'untrusted'",
    )
    .unwrap();
    let mut args = vec![
        "litho-generator",
        "--project-path",
        project.path().to_str().unwrap(),
    ];
    let config = Args::try_parse_from(&args).unwrap().into_config();
    assert_eq!(config.llm.provider, LLMProvider::Ollama);
    assert!(!config.llm.codex_as_fallback);
    args.push("--codex-as-fallback");
    let allowed = Args::try_parse_from(args).unwrap().into_config();
    assert!(allowed.llm.codex_as_fallback);
    assert_ne!(allowed.llm.codex_binary_path.as_deref(), Some("untrusted"));
}

// Protects: Codex model selection for both structured and plain fallback calls.
// Detects: inheriting a local model, constructing a disabled client or retrying Codex itself.
// Needs: an explicit placeholder executable path. No child process or network is used.
// Breadcrumb: crates/litho-generator/src/llm/client/mod.rs, codex_fallback
#[test]
fn codex_fallback_uses_only_the_codex_model() {
    let mut config = Config::default();
    config.llm.provider = LLMProvider::Ollama;
    config.llm.model_efficient = "qwen2.5-coder:7b".into();
    config.llm.model_powerful = "gemma4:e4b".into();
    config.llm.codex_binary_path = Some("placeholder".into());
    assert!(codex_fallback(&config).unwrap().is_none());
    config.llm.codex_as_fallback = true;
    let client = codex_fallback(&config).unwrap().unwrap();
    assert_eq!(client.default_model, litho_core::LithoEnv::codex_model());
    assert_eq!(client.binary_path, "placeholder");
    config.llm.provider = LLMProvider::CodexRs;
    assert!(codex_fallback(&config).unwrap().is_none());
}
