//! Exercise reference reporting using a real temporary source tree.
use assert_cmd::Command;
use std::fs;

// Protects: real file:line references and an opt-in nonvacuous validation exit code.
// Detects: treating a line suffix as part of the filename, silent empty passes and escapes.
// Needs: a temporary project, two-line Rust source, Markdown and the litho executable.
// Breadcrumb: crates/litho-cli/src/main.rs, cmd_validate
#[test]
fn require_references_and_check_line_bounds() -> std::io::Result<()> {
    let temp = tempfile::tempdir()?;
    let project = temp.path().join("project");
    let docs = project.join("docs");
    let file = docs.join("index.md");
    fs::create_dir_all(&docs)?;
    fs::create_dir_all(project.join("src"))?;
    fs::create_dir(project.join(".git"))?;
    fs::write(project.join("src/lib.rs"), "fn first() {}\r\nfn last() {}")?;
    fs::write(temp.path().join("outside.rs"), "private")?;
    let run = |strict| {
        let mut cmd = Command::new(assert_cmd::cargo::cargo_bin!("litho"));
        cmd.arg("validate").arg(&docs);
        if strict {
            cmd.arg("--strict");
        }
        cmd.output()
    };
    fs::write(project.join("Cargo.toml"), "[package]")?;
    fs::write(&file, "See `Cargo.toml:1`.")?;
    assert!(run(true)?.status.success());
    fs::write(&file, "See `src/lib.rs:2` and `src/lib.rs`.")?;
    let report = run(false)?;
    assert!(String::from_utf8_lossy(&report.stdout).contains("No issues found"));
    assert!(run(true)?.status.success());
    for invalid in [
        "src/lib.rs:0",
        "Cargo.toml:999999",
        "src/lib.rs:3",
        "src/gone.rs",
        "../outside.rs:1",
    ] {
        fs::write(&file, format!("See `src/lib.rs` and `{invalid}`."))?;
        let report = run(true)?;
        assert!(!report.status.success(), "{invalid}");
        assert!(
            String::from_utf8_lossy(&report.stdout)
                .contains(&format!("broken reference `{invalid}`"))
        );
        assert!(run(false)?.status.success());
    }
    fs::write(
        &file,
        r"See `src\lib.rs:1`, `src/*.rs` and `https://example.org/web.rs`.",
    )?;
    assert!(run(true)?.status.success());
    fs::write(&file, "No citations.")?;
    assert!(!run(true)?.status.success());
    fs::remove_file(file)?;
    assert!(!run(true)?.status.success());
    Ok(())
}
