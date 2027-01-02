use anyhow::Context;
use anyhow::Result;
use serde::Deserialize;
use std::collections::HashMap;
use std::collections::HashSet;
use std::path::Component;
use std::path::Path;
use std::path::PathBuf;
use std::time::Duration;

use crate::config::Config;
use crate::default_client::build_reqwest_client;

const REMOTE_SKILLS_API_TIMEOUT: Duration = Duration::from_secs(30);

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RemoteSkillSummary {
    pub id: String,
    pub name: String,
    pub description: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RemoteSkillDownload {
    pub id: String,
    pub name: String,
    pub base_sediment_id: String,
    pub files: HashMap<String, RemoteSkillFileRange>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RemoteSkillDownloadResult {
    pub id: String,
    pub name: String,
    pub path: PathBuf,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RemoteSkillFileRange {
    pub start: u64,
    pub length: u64,
}

#[derive(Debug, Deserialize)]
struct RemoteSkillsResponse {
    hazelnuts: Vec<RemoteSkill>,
}

#[derive(Debug, Deserialize)]
struct RemoteSkill {
    id: String,
    name: String,
    description: String,
}

#[derive(Debug, Deserialize)]
struct RemoteSkillsDownloadResponse {
    hazelnuts: Vec<RemoteSkillDownloadPayload>,
}

#[derive(Debug, Deserialize)]
struct RemoteSkillDownloadPayload {
    id: String,
    name: String,
    #[serde(rename = "base_sediment_id")]
    base_sediment_id: String,
    files: HashMap<String, RemoteSkillFileRangePayload>,
}

#[derive(Debug, Deserialize)]
struct RemoteSkillFileRangePayload {
    start: u64,
    length: u64,
}

pub async fn list_remote_skills(config: &Config) -> Result<Vec<RemoteSkillSummary>> {
    let base_url = config.chatgpt_base_url.trim_end_matches('/');
    let base_url = base_url.strip_suffix("/backend-api").unwrap_or(base_url);
    let url = format!("{base_url}/public-api/hazelnuts/");

    let client = build_reqwest_client();
    let response = client
        .get(&url)
        .timeout(REMOTE_SKILLS_API_TIMEOUT)
        .query(&[("product_surface", "codex")])
        .send()
        .await
        .with_context(|| format!("Failed to send request to {url}"))?;

    let status = response.status();
    let body = response.text().await.unwrap_or_default();
    if !status.is_success() {
        anyhow::bail!("Request failed with status {status} from {url}: {body}");
    }

    let parsed: RemoteSkillsResponse =
        serde_json::from_str(&body).context("Failed to parse skills response")?;

    Ok(parsed
        .hazelnuts
        .into_iter()
        .map(|skill| RemoteSkillSummary {
            id: skill.id,
            name: skill.name,
            description: skill.description,
        })
        .collect())
}

pub async fn download_remote_skill(
    config: &Config,
    hazelnut_id: &str,
    is_preload: bool,
) -> Result<RemoteSkillDownloadResult> {
    let hazelnut = fetch_remote_skill(config, hazelnut_id).await?;

    let client = build_reqwest_client();
    let base_url = config.chatgpt_base_url.trim_end_matches('/');
    let base_url = base_url.strip_suffix("/backend-api").unwrap_or(base_url);
    let url = format!("{base_url}/public-api/hazelnuts/{hazelnut_id}/export");
    let response = client
        .get(&url)
        .timeout(REMOTE_SKILLS_API_TIMEOUT)
        .send()
        .await
        .with_context(|| format!("Failed to send download request to {url}"))?;

    let status = response.status();
    let body = response.bytes().await.context("Failed to read download")?;
    if !status.is_success() {
        let body_text = String::from_utf8_lossy(&body);
        anyhow::bail!("Download failed with status {status} from {url}: {body_text}");
    }

    if !is_zip_payload(&body) {
        anyhow::bail!("Downloaded remote skill payload is not a zip archive");
    }

    let preferred_dir_name = if hazelnut.name.trim().is_empty() {
        None
    } else {
        Some(hazelnut.name.as_str())
    };
    let dir_name = preferred_dir_name
        .and_then(validate_dir_name_format)
        .or_else(|| validate_dir_name_format(&hazelnut.id))
        .ok_or_else(|| anyhow::anyhow!("Remote skill has no valid directory name"))?;
    let output_root = if is_preload {
        config
            .codex_home
            .join("vendor_imports")
            .join("skills")
            .join("skills")
            .join(".curated")
    } else {
        config.codex_home.join("skills").join("downloaded")
    };
    let output_dir = output_root.join(dir_name);
    tokio::fs::create_dir_all(&output_dir)
        .await
        .context("Failed to create downloaded skills directory")?;

    let allowed_files = hazelnut.files.keys().cloned().collect::<HashSet<String>>();
    let zip_bytes = body.to_vec();
    let output_dir_clone = output_dir.clone();
    let prefix_candidates = vec![hazelnut.name.clone(), hazelnut.id.clone()];
    tokio::task::spawn_blocking(move || {
        extract_zip_to_dir(
            zip_bytes,
            &output_dir_clone,
            &allowed_files,
            &prefix_candidates,
        )
    })
    .await
    .context("Zip extraction task failed")??;

    Ok(RemoteSkillDownloadResult {
        id: hazelnut.id,
        name: hazelnut.name,
        path: output_dir,
    })
}

fn safe_join(base: &Path, name: &str) -> Result<PathBuf> {
    let path = Path::new(name);
    for component in path.components() {
        match component {
            Component::Normal(_) => {}
            _ => {
                anyhow::bail!("Invalid file path in remote skill payload: {name}");
            }
        }
    }
    Ok(base.join(path))
}

fn validate_dir_name_format(name: &str) -> Option<String> {
    let mut components = Path::new(name).components();
    match (components.next(), components.next()) {
        (Some(Component::Normal(component)), None) => {
            let value = component.to_string_lossy().to_string();
            if value.is_empty() { None } else { Some(value) }
        }
        _ => None,
    }
}

fn is_zip_payload(bytes: &[u8]) -> bool {
    bytes.starts_with(b"PK\x03\x04")
        || bytes.starts_with(b"PK\x05\x06")
        || bytes.starts_with(b"PK\x07\x08")
}

// Litho builds this module with zip 9. The standalone Codex snapshot still uses
// zip 2. Keep each reader's own filename decoding and propagate decoding errors.
trait DecodedZipName {
    fn decoded_name(self) -> zip::result::ZipResult<String>;
}

impl DecodedZipName for &str {
    fn decoded_name(self) -> zip::result::ZipResult<String> {
        Ok(self.to_owned())
    }
}

impl DecodedZipName for zip::result::ZipResult<std::borrow::Cow<'_, str>> {
    fn decoded_name(self) -> zip::result::ZipResult<String> {
        self.map(std::borrow::Cow::into_owned)
    }
}

fn extract_zip_to_dir(
    bytes: Vec<u8>,
    output_dir: &Path,
    allowed_files: &HashSet<String>,
    prefix_candidates: &[String],
) -> Result<()> {
    let cursor = std::io::Cursor::new(bytes);
    let mut archive = zip::ZipArchive::new(cursor).context("Failed to open zip archive")?;
    for i in 0..archive.len() {
        let mut file = archive.by_index(i).context("Failed to read zip entry")?;
        if file.is_dir() {
            continue;
        }
        let raw_name = file
            .name()
            .decoded_name()
            .context("Failed to read zip entry name")?;
        let normalized = normalize_zip_name(&raw_name, prefix_candidates);
        let Some(normalized) = normalized else {
            continue;
        };
        if !allowed_files.contains(&normalized) {
            continue;
        }
        let file_path = safe_join(output_dir, &normalized)?;
        if let Some(parent) = file_path.parent() {
            std::fs::create_dir_all(parent)
                .with_context(|| format!("Failed to create parent dir for {normalized}"))?;
        }
        let mut out = std::fs::File::create(&file_path)
            .with_context(|| format!("Failed to create file {normalized}"))?;
        std::io::copy(&mut file, &mut out)
            .with_context(|| format!("Failed to write skill file {normalized}"))?;
    }
    Ok(())
}

fn normalize_zip_name(name: &str, prefix_candidates: &[String]) -> Option<String> {
    let mut trimmed = name.trim_start_matches("./");
    for prefix in prefix_candidates {
        if prefix.is_empty() {
            continue;
        }
        let prefix = format!("{prefix}/");
        if let Some(rest) = trimmed.strip_prefix(&prefix) {
            trimmed = rest;
            break;
        }
    }
    if trimmed.is_empty() {
        None
    } else {
        Some(trimmed.to_string())
    }
}

async fn fetch_remote_skill(config: &Config, hazelnut_id: &str) -> Result<RemoteSkillDownload> {
    let base_url = config.chatgpt_base_url.trim_end_matches('/');
    let base_url = base_url.strip_suffix("/backend-api").unwrap_or(base_url);
    let url = format!("{base_url}/public-api/hazelnuts/");

    let client = build_reqwest_client();
    let response = client
        .get(&url)
        .timeout(REMOTE_SKILLS_API_TIMEOUT)
        .query(&[("product_surface", "codex")])
        .send()
        .await
        .with_context(|| format!("Failed to send request to {url}"))?;

    let status = response.status();
    let body = response.text().await.unwrap_or_default();
    if !status.is_success() {
        anyhow::bail!("Request failed with status {status} from {url}: {body}");
    }

    let parsed: RemoteSkillsDownloadResponse =
        serde_json::from_str(&body).context("Failed to parse skills response")?;
    let hazelnut = parsed
        .hazelnuts
        .into_iter()
        .find(|hazelnut| hazelnut.id == hazelnut_id)
        .ok_or_else(|| anyhow::anyhow!("Remote skill {hazelnut_id} not found"))?;

    Ok(RemoteSkillDownload {
        id: hazelnut.id,
        name: hazelnut.name,
        base_sediment_id: hazelnut.base_sediment_id,
        files: hazelnut
            .files
            .into_iter()
            .map(|(name, range)| {
                (
                    name,
                    RemoteSkillFileRange {
                        start: range.start,
                        length: range.length,
                    },
                )
            })
            .collect(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use pretty_assertions::assert_eq;
    use std::io::Write;
    use zip::write::SimpleFileOptions;

    /// A deflated archive as the skill download delivers it.
    fn skill_zip(entries: &[(&str, &str)]) -> Result<Vec<u8>> {
        let mut writer = zip::ZipWriter::new(std::io::Cursor::new(Vec::new()));
        for (name, body) in entries {
            writer.start_file(*name, SimpleFileOptions::default())?;
            writer.write_all(body.as_bytes())?;
        }
        Ok(writer.finish()?.into_inner())
    }

    // Protects: both supported ZIP readers supply decoded names to the path checks.
    // Detects: changing a Unicode filename or accepting a failed decode as a filename.
    // Needs: no filesystem or network.
    // Breadcrumb: external/codex-rs/codex-rs/core/src/skills/remote.rs, DecodedZipName
    #[test]
    fn extraction_preserves_decoded_names_and_propagates_errors() -> Result<()> {
        use std::borrow::Cow;
        use zip::result::ZipError;
        use zip::result::ZipResult;

        let name = "résumé.md";
        let decoded: ZipResult<Cow<'_, str>> = Ok(Cow::Borrowed(name));
        let invalid: ZipResult<Cow<'_, str>> = Err(ZipError::UnsupportedArchive(
            "unsupported entry name encoding",
        ));
        assert_eq!(name.decoded_name()?, name);
        assert_eq!(decoded.decoded_name()?, name);
        assert!(matches!(
            invalid.decoded_name(),
            Err(ZipError::UnsupportedArchive(
                "unsupported entry name encoding"
            ))
        ));
        Ok(())
    }

    // Protects: only requested skill files are installed after removing the archive prefix.
    // Detects: a broken ZIP reader, incorrect prefix handling, or ignoring the allowlist.
    // Needs: a writable temporary directory and an in-memory archive.
    // Breadcrumb: external/codex-rs/codex-rs/core/src/skills/remote.rs, extract_zip_to_dir
    #[test]
    fn extraction_writes_only_the_listed_files_under_the_skill_prefix() -> Result<()> {
        let out = tempfile::tempdir()?;
        let bytes = skill_zip(&[("skill/SKILL.md", "body"), ("skill/unlisted.md", "no")])?;

        extract_zip_to_dir(
            bytes,
            out.path(),
            &HashSet::from(["SKILL.md".to_string()]),
            &["skill".to_string()],
        )?;

        let written = std::fs::read_to_string(out.path().join("SKILL.md"))?;
        assert_eq!(written, "body");
        assert!(!out.path().join("unlisted.md").exists());
        Ok(())
    }

    // Protects: even a listed file cannot leave the destination directory.
    // Detects: bypassing safe_join, silently skipping the entry, or an unrelated read failure.
    // Needs: a writable temporary directory and an in-memory archive.
    // Breadcrumb: external/codex-rs/codex-rs/core/src/skills/remote.rs, safe_join
    #[test]
    fn extraction_refuses_a_listed_entry_that_leaves_the_output_dir() -> Result<()> {
        let root = tempfile::tempdir()?;
        let out = root.path().join("out");
        let bytes = skill_zip(&[("../escape.md", "body")])?;

        let result = extract_zip_to_dir(
            bytes,
            &out,
            &HashSet::from(["../escape.md".to_string()]),
            &[],
        );

        let Err(error) = result else {
            anyhow::bail!("accepted a listed parent directory component");
        };
        assert_eq!(
            error.to_string(),
            "Invalid file path in remote skill payload: ../escape.md"
        );
        assert!(!root.path().join("escape.md").exists());
        Ok(())
    }
}
