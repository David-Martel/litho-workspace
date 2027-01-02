use super::*;
use crate::{
    cache::CacheManager,
    config::{Config, LLMProvider},
    llm::client::LLMClient,
    memory::Memory,
};
use std::path::Path;
use tokio::sync::RwLock;

const MARKDOWN: &str = "# Résumé 🦀\n\n```rust\nlet name = \"C:\\\\src\";\n```\n";

fn context(dir: &Path) -> Result<GeneratorContext> {
    let mut config = Config::default();
    config.cache.cache_dir = dir.to_owned();
    config.cache.sqlite_enabled = false;
    config.llm.provider = LLMProvider::Ollama;
    config.llm.api_base_url = "http://127.0.0.1:1".into();
    config.llm.model_efficient = "fixture".into();
    config.llm.ollama_auto_pull_missing_models = false;
    config.llm.codex_as_fallback = false;
    let cache = CacheManager::new(config.cache.clone(), config.target_language.clone());
    Ok(GeneratorContext {
        llm_client: LLMClient::new(config.clone())?,
        config,
        cache_manager: Arc::new(RwLock::new(cache)),
        memory: Arc::new(RwLock::new(Memory::new())),
    })
}

fn params(scope: &str) -> AgentExecuteParams {
    AgentExecuteParams {
        prompt_sys: "system".into(),
        prompt_user: "user".into(),
        cache_scope: scope.into(),
        log_tag: "fixture".into(),
        model_preference: ModelPreference::Efficient,
    }
}

fn key(ctx: &GeneratorContext, model: Option<&str>, route: &str) -> String {
    let signature = llm_cache_signature(&ctx.config.llm, model, None);
    format!("system|user|{route}|{signature}")
}

async fn seed(ctx: &GeneratorContext, scope: &str, key: &str, reply: &str) -> Result<()> {
    let tokens = estimate_token_usage("system user", reply);
    ctx.cache_manager
        .write()
        .await
        .set_with_tokens(scope, key, reply, tokens)
        .await?;
    Ok(())
}

// Protects: plain and tool-assisted Markdown across memory hits and disk reloads.
// Detects: re-encoding a cached string as JSON or serving the wrong prompt route.
// Needs: a temporary file cache and synthetic replies, without a model server.
// Breadcrumb: crates/litho-generator/src/generator/agent_executor.rs, prompt_with_preference and prompt_with_tools_with_preference
#[tokio::test]
async fn cached_markdown_survives_memory_and_disk_hits() {
    let dir = tempfile::tempdir().unwrap();
    let ctx = context(dir.path()).unwrap();
    let plain = key(&ctx, Some("fixture"), "reply-prompt");
    let tools = key(&ctx, Some("fixture"), "reply-prompt+tool");
    let legacy = key(&ctx, None, "reply-prompt");
    let tool_reply = format!("Tools\n{MARKDOWN}");
    let legacy_reply = format!("Legacy\n{MARKDOWN}");
    seed(&ctx, "warm", &plain, MARKDOWN).await.unwrap();
    seed(&ctx, "warm", &tools, &tool_reply).await.unwrap();
    seed(&ctx, "warm", &legacy, &legacy_reply).await.unwrap();
    for client in [ctx, context(dir.path()).unwrap()] {
        assert_eq!(
            prompt_with_preference(&client, params("warm"))
                .await
                .unwrap(),
            MARKDOWN
        );
        assert_eq!(
            prompt_with_tools_with_preference(&client, params("warm"))
                .await
                .unwrap(),
            tool_reply
        );
        assert_eq!(prompt(&client, params("warm")).await.unwrap(), legacy_reply);
    }
}

// Protects: the second text cache lookup when another caller finishes the same prompt.
// Detects: a waiting caller receiving escaped text after an initial cache miss.
// Needs: an isolated file cache and a held prompt lock to simulate an in-flight writer.
// Breadcrumb: crates/litho-generator/src/generator/agent_executor.rs, prompt
#[tokio::test]
async fn waiting_prompt_receives_original_markdown() {
    let dir = tempfile::tempdir().unwrap();
    let ctx = context(dir.path()).unwrap();
    let legacy = key(&ctx, None, "reply-prompt");
    let lock = acquire_in_flight_prompt_lock(&coalesce_prompt_key("waiting", &legacy)).await;
    let guard = lock.lock().await;
    let writer = async {
        // The map and this fixture own two handles. A third means the reader missed.
        while Arc::strong_count(&lock) < 3 {
            tokio::task::yield_now().await;
        }
        seed(&ctx, "waiting", &legacy, MARKDOWN).await.unwrap();
        drop(guard);
    };
    let (reply, ()) = tokio::time::timeout(std::time::Duration::from_secs(5), async {
        tokio::join!(prompt(&ctx, params("waiting")), writer)
    })
    .await
    .expect("prompt did not reach the in-flight lock");
    assert_eq!(reply.unwrap(), MARKDOWN);
}
