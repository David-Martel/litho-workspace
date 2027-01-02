use assert_cmd::Command;

// Protects: the default provider and available choices in each binary distribution.
// Detects: advertising an unlinked provider, changing the full default or hiding exec.
// Needs: the built litho executable. No account, model or network is required.
// Breadcrumb: crates/litho-cli/src/main.rs, GenerateArgs and Provider
#[test]
fn generate_help_matches_compiled_providers() {
    let mut cmd = Command::new(assert_cmd::cargo::cargo_bin!("litho"));
    let output = cmd.args(["generate", "--help"]).output().unwrap();
    assert!(output.status.success());
    assert!(output.stderr.is_empty());
    let help = String::from_utf8(output.stdout).unwrap();
    assert!(help.contains("codex-exec"), "{help}");
    let embedded = cfg!(feature = "codex-lib");
    let default = if embedded { "codex-lib" } else { "codex-exec" };
    assert!(help.contains(&format!("[default: {default}]")), "{help}");
    assert_eq!(help.contains("codex-lib"), embedded, "{help}");
}

// Protects: explicit provider selection before any source files are read.
// Detects: silent fallback when an unavailable library provider is requested.
// Needs: the built litho executable and a temporary directory with no project.
// Breadcrumb: crates/litho-cli/src/main.rs, Provider and cmd_generate
#[test]
fn generate_rejects_unavailable_providers_before_extraction() {
    let temp = tempfile::tempdir().unwrap();
    for provider in ["codex-exec", "codex-lib", "unknown-provider"] {
        let mut cmd = Command::new(assert_cmd::cargo::cargo_bin!("litho"));
        let result = cmd
            .current_dir(temp.path())
            .args(["generate", "missing", "--provider", provider])
            .output()
            .unwrap();
        let error = String::from_utf8(result.stderr).unwrap();
        let available =
            provider == "codex-exec" || (provider == "codex-lib" && cfg!(feature = "codex-lib"));
        if available {
            assert_eq!(result.status.code(), Some(1), "{error}");
            assert!(error.contains("project path does not exist"), "{error}");
        } else {
            assert_eq!(result.status.code(), Some(2), "{error}");
            assert!(
                error.contains("invalid value") && error.contains(provider),
                "{error}"
            );
        }
    }
}
