use super::{LLMConfig, LLMProvider, run_sections};
use anyhow::Result;
use std::cell::RefCell;
use std::collections::HashSet;

const SECTIONS: [&str; 3] = ["Overview", "Architecture", "Workflow"];

// Protects opt-in concurrency in compose/mod.rs::run_sections. Poll pending
// editors once to catch both serialization and oversubscription without timers.
// Needs only Tokio and in-memory editor futures.
#[tokio::test]
async fn only_explicit_ollama_capacity_overlaps_editors() {
    for (provider, slots, max_parallels, expected) in [
        (LLMProvider::Ollama, Some(2), 8, 2),
        (LLMProvider::Ollama, Some(8), 2, 2),
        (LLMProvider::Ollama, Some(8), 8, 3),
        (LLMProvider::Ollama, Some(0), 8, 1),
        (LLMProvider::Ollama, Some(3), 0, 1),
        (LLMProvider::Ollama, None, 8, 1),
        (LLMProvider::CodexRs, Some(3), 8, 1),
        (LLMProvider::OpenAI, Some(3), 8, 1),
    ] {
        let llm = LLMConfig {
            provider,
            ollama_max_in_flight: slots,
            max_parallels,
            ..Default::default()
        };
        let started = RefCell::new(Vec::new());
        let jobs = SECTIONS.map(|name| {
            let started = &started;
            (name, async move {
                started.borrow_mut().push(name);
                std::future::pending::<Result<String>>().await
            })
        });
        let mut run = std::pin::pin!(run_sections(&llm, None, jobs));
        assert!(futures::poll!(&mut run).is_pending());
        assert_eq!(started.borrow().as_slice(), &SECTIONS[..expected]);
    }
}

// Protects incremental output in compose/mod.rs::run_sections. A skipped
// editor must never start, and every selected editor must finish exactly once.
// Needs only Tokio and in-memory futures.
#[tokio::test]
async fn selective_run_only_polls_requested_sections() -> Result<()> {
    let llm = LLMConfig {
        provider: LLMProvider::Ollama,
        ollama_max_in_flight: Some(2),
        max_parallels: 2,
        ..Default::default()
    };
    let affected = HashSet::from(["Overview".to_owned(), "Workflow".to_owned()]);
    let completed = RefCell::new(Vec::new());
    let jobs = SECTIONS.map(|name| {
        let completed = &completed;
        (name, async move {
            tokio::task::yield_now().await;
            completed.borrow_mut().push(name);
            Ok(String::new())
        })
    });
    run_sections(&llm, Some(&affected), jobs).await?;
    completed.borrow_mut().sort_unstable();
    assert_eq!(completed.into_inner(), ["Overview", "Workflow"]);
    Ok(())
}

// Protects compose/mod.rs::run_sections error propagation. The second editor's
// failure must cancel a pending peer and leave queued work untouched.
// Needs only Tokio and a fake editor that never returns.
#[tokio::test]
async fn failed_editor_stops_the_stage() {
    let llm = LLMConfig {
        provider: LLMProvider::Ollama,
        ollama_max_in_flight: Some(2),
        max_parallels: 2,
        ..Default::default()
    };
    let started = RefCell::new(Vec::new());
    let jobs = SECTIONS.map(|name| {
        let started = &started;
        (name, async move {
            started.borrow_mut().push(name);
            if name == "Architecture" {
                anyhow::bail!("editor failed");
            }
            std::future::pending::<Result<String>>().await
        })
    });
    let mut run = std::pin::pin!(run_sections(&llm, None, jobs));
    assert!(matches!(
        futures::poll!(&mut run),
        std::task::Poll::Ready(Err(e)) if e.to_string() == "editor failed"
    ));
    assert_eq!(started.borrow().as_slice(), &SECTIONS[..2]);
}
