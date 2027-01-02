//! Regression coverage for the input gate in the generate command.
use assert_cmd::Command;

// Protects: a source-free project cannot generate a successful documentation run.
// Detects: creating output or reaching the provider before checking extracted files.
// Needs: an empty project and a missing provider binary in a private directory.
// Breadcrumb: crates/litho-cli/src/main.rs, cmd_generate
#[test]
fn empty_project_stops_before_output_or_provider_setup() {
    let temp = tempfile::tempdir().unwrap();
    let project = temp.path().join("empty");
    std::fs::create_dir(&project).unwrap();
    let output = temp.path().join("docs");
    let result = Command::new(assert_cmd::cargo::cargo_bin!("litho"))
        .arg("generate")
        .arg(&project)
        .args(["--provider", "codex-exec", "--output"])
        .arg(&output)
        .env("CODEX_BINARY_PATH", temp.path().join("missing"))
        .output()
        .unwrap();

    let stderr = String::from_utf8_lossy(&result.stderr);
    assert!(!result.status.success());
    assert!(stderr.contains("no readable source files"), "{stderr}");
    assert!(!stderr.contains("provider is not ready"));
    assert!(!output.exists());
}
