use super::{Language, PathBuf, Result, collect_ast_grep_hints_with_runner, query_succeeded};

// Protects: Rust symbols before and after a query that matches no files.
// Detects: dropping a whole batch when ast-grep exits 1 with both streams empty.
// Needs: simulated JSON stream records and a silent miss between them.
// Breadcrumb: crates/litho-extract/src/parser.rs, query_succeeded
#[test]
fn silent_miss_keeps_matches_from_other_queries() {
    let runner = |_: &str, _: &str, pattern: &str, _: &[PathBuf]| -> Result<String> {
        let name = match pattern {
            "pub fn $NAME($$$ARGS) -> $RET {$$$BODY}" => "dispatch_parcel",
            "pub struct $NAME {$$$BODY}" => "ParcelCounter",
            _ => {
                anyhow::ensure!(query_succeeded(Some(1), b"", b""), "silent miss rejected");
                return Ok(String::new());
            }
        };
        let record = serde_json::json!({
            "text": name, "file": "src/lib.rs", "range": {"start": {"line": 1}},
            "metaVariables": {"single": {"NAME": {"text": name}}}
        })
        .to_string();
        assert!(query_succeeded(Some(0), record.as_bytes(), b""));
        Ok(record)
    };
    let path = PathBuf::from("src/lib.rs");
    let files = [(path.clone(), Language::Rust)];
    let hints = collect_ast_grep_hints_with_runner(&files, "sg", &runner).unwrap();
    let symbols = &hints[&path].interfaces;
    assert!(symbols.iter().any(|s| s.name == "dispatch_parcel"));
    assert!(symbols.iter().any(|s| s.name == "ParcelCounter"));
}

// Protects: nonzero and abnormal exits with diagnostics or partial output.
// Detects: accepting all exit-1 results or ignoring failures with empty output.
// Needs: simulated exit codes and output bytes, without an installed ast-grep.
// Breadcrumb: crates/litho-extract/src/parser.rs, query_succeeded
#[test]
fn diagnostics_partial_output_and_abnormal_exits_still_fail() {
    assert!(!query_succeeded(Some(1), b"", b"file not found"));
    assert!(!query_succeeded(Some(1), b"partial", b""));
    assert!(!query_succeeded(Some(8), b"", b""));
    assert!(!query_succeeded(None, b"", b""));
}

// Protects: portable default selection without bypassing a configured executable.
// Detects: preferring a deprecated alias or falling back from a bad explicit path.
// Needs: a simulated availability check independent of the host PATH.
// Breadcrumb: crates/litho-extract/src/parser.rs, resolve_ast_grep_binary
#[test]
fn binary_preference_respects_overrides_and_legacy_installs() {
    use super::resolve_ast_grep_binary as resolve;

    assert_eq!(resolve(None, None, |_| true).unwrap(), "ast-grep");
    assert_eq!(resolve(None, None, |b| b == "sg").unwrap(), "sg");
    assert!(resolve(None, None, |_| false).is_err());
    assert_eq!(
        resolve(Some(" tool "), Some("env"), |_| true).unwrap(),
        "tool"
    );
    assert_eq!(resolve(Some(" "), Some("env"), |_| true).unwrap(), "env");
    assert!(resolve(Some("missing"), None, |b| b != "missing").is_err());
}
