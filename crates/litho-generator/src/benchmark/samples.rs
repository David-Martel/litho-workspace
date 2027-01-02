use super::{CandidateProfile, completed_sample, prepare_run_directory, summarize_samples};
use std::fs;

// Protects: benchmarks that generate documentation into a fresh output directory.
// Detects: counting a no-op, a report alone or an empty document as a successful run.
// Needs: temporary output files and a valid synthetic validation report.
// Breadcrumb: crates/litho-generator/src/benchmark.rs, completed_sample
#[test]
fn completed_runs_require_nonempty_documentation() {
    let dir = tempfile::tempdir().unwrap();
    let output = dir.path().join("docs");
    let sample = || completed_sample(&output, 1, "incremental".into(), 1.0);
    assert!(!sample().succeeded);
    fs::create_dir(&output).unwrap();
    let report = serde_json::json!({
        "findings": [], "quality_score": 0.75, "completeness_score": 1.0,
        "accuracy_score": 1.0, "freshness_score": 1.0, "grounding_score": 1.0,
        "coherence_score": 1.0, "helpfulness_score": 1.0
    });
    fs::write(output.join("validation-report.json"), report.to_string()).unwrap();
    assert!(!sample().succeeded);
    fs::write(output.join("index.md"), "").unwrap();
    let empty = sample();
    assert!(!empty.succeeded);
    assert!(empty.error_message.unwrap().contains("no nonempty"));
    assert_eq!(empty.quality_score, None);

    for name in ["index.md", "index.html"] {
        let file = output.join(name);
        fs::write(&file, "docs").unwrap();
        let valid = sample();
        assert!(valid.succeeded);
        assert_eq!(valid.quality_score, Some(0.75));
        assert_eq!(valid.doc_bytes, Some(4));
        fs::remove_file(file).unwrap();
    }
}

// Protects: throughput and latency comparisons when some measured runs fail.
// Detects: failed runs inflating timing or quality, or disappearing from the success denominator.
// Needs: one successful sample, two slow failures and no model server.
// Breadcrumb: crates/litho-generator/src/benchmark.rs, summarize_samples
#[test]
fn failed_runs_only_reduce_success_rate() {
    let dir = tempfile::tempdir().unwrap();
    fs::write(dir.path().join("index.md"), "docs").unwrap();
    let mut ok = completed_sample(dir.path(), 1, "cold".into(), 2.0);
    ok.quality_score = Some(0.75);
    let mut failed = ok.clone();
    failed.succeeded = false;
    failed.duration_seconds = 90.0;
    failed.quality_score = Some(1.0);
    failed.doc_bytes = Some(9000);
    let mut incremental = failed.clone();
    incremental.mode = "incremental".into();
    let profile = CandidateProfile {
        id: "test".into(),
        model: "test".into(),
        profile: "test".into(),
        context_window: 1024,
        num_predict: 16,
        max_in_flight: 1,
        temperature: None,
        top_p: None,
        top_k: None,
        repeat_penalty: None,
    };
    let result = summarize_samples(&profile, None, 0.5, vec![ok, failed, incremental]);
    assert_eq!(result.success_rate, 1.0 / 3.0);
    assert_eq!(result.avg_quality_score, 0.75);
    assert_eq!(result.avg_throughput_bytes_per_second, 2.0);
    assert_eq!(result.avg_duration_seconds, 2.0);
    assert_eq!(result.p95_duration_seconds, 2.0);
    assert_eq!(result.avg_cold_duration_seconds, 2.0);
    assert_eq!(result.avg_incremental_duration_seconds, 0.0);
}

// Protects: isolation between benchmark runs that reuse the same slot.
// Detects: ignoring cleanup failures or keeping documents from an older run.
// Needs: a temporary run directory and a regular file blocking directory cleanup.
// Breadcrumb: crates/litho-generator/src/benchmark.rs, prepare_run_directory
#[test]
fn run_directory_must_be_cleared_before_generation() {
    let temp = tempfile::tempdir().unwrap();
    let slot = temp.path().join("run");
    prepare_run_directory(&slot).unwrap();
    fs::write(slot.join("stale.md"), "stale").unwrap();
    prepare_run_directory(&slot).unwrap();
    assert!(slot.read_dir().unwrap().next().is_none());

    let blocked = temp.path().join("blocked");
    fs::write(&blocked, "keep").unwrap();
    let err = prepare_run_directory(&blocked).unwrap_err();
    assert!(err.to_string().contains("clear benchmark run"));
    assert_eq!(fs::read_to_string(blocked).unwrap(), "keep");
}
