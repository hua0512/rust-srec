//! STRM processor: writes one `.strm` link file per media input.
//!
//! A `.strm` file holds a single link that a media server plays in place of a
//! local file, so recordings that were uploaded to remote storage still appear
//! in a library. The link comes from a template, because the processor only
//! knows the local file: the caller keeps the template in step with the
//! destination its upload step writes to.

use std::borrow::Cow;
use std::collections::HashMap;
use std::path::{Path, PathBuf};

use async_trait::async_trait;
use percent_encoding::{AsciiSet, NON_ALPHANUMERIC, utf8_percent_encode};
use serde::{Deserialize, Serialize};
use tokio::fs;
use tracing::debug;

use super::outputs::OutputBatch;
use super::traits::{
    ConfigProblem, Processor, ProcessorContext, ProcessorInput, ProcessorOutput, ProcessorType,
    TimeAnchor,
};
use crate::openlist;
use srec_core::CoreResult as Result;
use srec_core::domain::filename::sanitize_filename;
use srec_core::domain::processor::{
    FileKind, Needs, ProcessorContract, Produces, SkipReason, SkippedInput, StepDestination,
};

/// What `copy_companions` copies beside the link files.
const COMPANION_KINDS: &[FileKind] = &[FileKind::Image, FileKind::Chat, FileKind::Subtitle];

/// Everything outside RFC 3986's unreserved set, so an inserted value can
/// never add a path separator, query or fragment to the link.
const VALUE_ENCODE_SET: &AsciiSet = &NON_ALPHANUMERIC
    .remove(b'-')
    .remove(b'.')
    .remove(b'_')
    .remove(b'~');

/// Configuration for the STRM processor.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct StrmConfig {
    /// Directory the `.strm` files are written to. Supports the streamer,
    /// session and time placeholders.
    pub destination: Option<String>,

    /// Link written into each `.strm` file. Supports the same placeholders as
    /// `destination` plus `{filename}`, `{stem}` and `{ext}` of the media file.
    /// The values inserted into an `http(s)` link are percent-encoded; the
    /// template's own text and expanded time tokens are written as given.
    pub content: Option<String>,

    /// Timestamp source for the time placeholders of both templates. The
    /// default is the only one an upload step can share: `JobCreated` differs
    /// between any two steps.
    pub time_anchor: TimeAnchor,

    /// Copy image, chat and subtitle inputs into `destination`.
    pub copy_companions: bool,
}

impl Default for StrmConfig {
    fn default() -> Self {
        Self {
            destination: None,
            content: None,
            time_anchor: TimeAnchor::SessionStart,
            copy_companions: false,
        }
    }
}

/// Processor that writes `.strm` link files for media inputs.
pub struct StrmProcessor;

impl StrmProcessor {
    pub fn new() -> Self {
        Self
    }
}

impl Default for StrmProcessor {
    fn default() -> Self {
        Self::new()
    }
}

/// Replace every `{name}` that `value` knows, in one pass over `template`, so
/// placeholder-like text inside an inserted value is never expanded again.
/// Unknown names stay as written.
fn fill_placeholders<'a>(template: &str, value: impl Fn(&str) -> Option<Cow<'a, str>>) -> String {
    let mut out = String::with_capacity(template.len());
    let mut rest = template;
    while let Some(open) = rest.find('{') {
        out.push_str(&rest[..open]);
        let after_open = &rest[open + 1..];
        match after_open
            .find('}')
            .and_then(|close| Some((close, value(&after_open[..close])?)))
        {
            Some((close, replacement)) => {
                out.push_str(&replacement);
                rest = &after_open[close + 1..];
            }
            // Step past the brace only, so `{{stem}}` still expands the inner name.
            None => {
                out.push('{');
                rest = after_open;
            }
        }
    }
    out.push_str(rest);
    out
}

/// Whether a link built from `template` is an `http(s)` URL, not a file path.
fn is_http_link(template: &str) -> bool {
    ["http://", "https://"].iter().any(|scheme| {
        template
            .get(..scheme.len())
            .is_some_and(|start| start.eq_ignore_ascii_case(scheme))
    })
}

/// The link for `media`, from a `content` template whose time tokens are
/// already expanded.
fn link_for(template: &str, input: &ProcessorInput, media: &Path) -> String {
    let url_encode = is_http_link(template);
    let part = |part: Option<&std::ffi::OsStr>| {
        part.map(|part| part.to_string_lossy().into_owned())
            .unwrap_or_default()
    };
    let (filename, stem, ext) = (
        part(media.file_name()),
        part(media.file_stem()),
        part(media.extension()),
    );
    // The values `expand_placeholders_at` inserts, so a link and an upload
    // destination built from the same template name the same folder.
    let streamer = input
        .streamer_name
        .as_deref()
        .map_or_else(|| input.streamer_id.clone(), sanitize_filename);
    let title = input
        .session_title
        .as_deref()
        .map(sanitize_filename)
        .unwrap_or_default();

    fill_placeholders(template, |name| {
        let value = match name {
            "streamer" => streamer.as_str(),
            "title" => title.as_str(),
            "platform" => input.platform.as_deref().unwrap_or_default(),
            "streamer_id" => input.streamer_id.as_str(),
            "session_id" => input.session_id.as_str(),
            "filename" => filename.as_str(),
            "stem" => stem.as_str(),
            "ext" => ext.as_str(),
            _ => return None,
        };
        Some(if url_encode {
            Cow::from(utf8_percent_encode(value, VALUE_ENCODE_SET))
        } else {
            Cow::Borrowed(value)
        })
    })
}

/// The saved AList/OpenList connection that signs links from `template`, when
/// they can be download links of such a server. Other links never load it, so
/// a connection that cannot be read fails only the jobs that may need it.
async fn link_signer(template: &str) -> Result<Option<openlist::Connection>> {
    if !is_http_link(template) || !template.contains("/d/") {
        return Ok(None);
    }
    match openlist::connection_store() {
        Some(store) => store.load().await,
        None => Ok(None),
    }
}

/// The name `path` shares with other inputs, ignoring case as some file
/// systems do.
fn name_key(path: &str) -> String {
    Path::new(path)
        .file_stem()
        .map(|stem| stem.to_string_lossy().to_lowercase())
        .unwrap_or_default()
}

/// Whether `dest` already is `source`, as when the destination template names
/// the recording's own directory. An unreadable pair counts as distinct; the
/// output batch then refuses to write over an input.
async fn is_same_file(source: &Path, dest: &Path) -> bool {
    let (source, dest) = (source.to_owned(), dest.to_owned());
    tokio::task::spawn_blocking(move || same_file::is_same_file(source, dest).unwrap_or(false))
        .await
        .unwrap_or(false)
}

#[async_trait]
impl Processor for StrmProcessor {
    fn contract(&self) -> ProcessorContract {
        ProcessorContract {
            accepts: &[FileKind::Video, FileKind::Audio],
            needs: Needs::Single,
            produces: Produces::Passthrough,
            passes_on_skipped: true,
            tools: &[],
            checked: true,
        }
    }

    fn destination(&self, config: &serde_json::Value) -> Option<StepDestination> {
        let config: StrmConfig = super::utils::step_config(config);
        Some(StepDestination {
            distinct_names: true,
            companions: if config.copy_companions {
                COMPANION_KINDS
            } else {
                &[]
            },
            ..StepDestination::folder(config.destination.as_deref())
        })
    }

    fn config_problem(&self, config: &serde_json::Value) -> Option<ConfigProblem> {
        if let Some(error) = super::utils::step_config_error::<StrmConfig>(config) {
            return Some(ConfigProblem::Invalid(error));
        }
        let config: StrmConfig = super::utils::step_config(config);
        [
            ("destination", config.destination),
            ("content", config.content),
        ]
        .into_iter()
        .find(|(_, value)| super::utils::is_blank(value.as_deref()))
        .map(|(setting, _)| ConfigProblem::Missing(setting))
    }

    fn processor_type(&self) -> ProcessorType {
        ProcessorType::Io
    }

    fn job_types(&self) -> Vec<&'static str> {
        vec!["strm"]
    }

    fn name(&self) -> &'static str {
        "StrmProcessor"
    }

    async fn process(
        &self,
        input: &ProcessorInput,
        ctx: &ProcessorContext,
    ) -> Result<ProcessorOutput> {
        let start = std::time::Instant::now();
        let config: StrmConfig =
            super::utils::parse_config_strict(input.config.as_deref(), "strm")?;

        if input.inputs.is_empty() {
            return Err(srec_core::CoreError::PipelineError(
                "No input files specified for strm".to_string(),
            ));
        }
        let required = |value: &Option<String>, what: &str| {
            value
                .as_deref()
                .map(str::trim)
                .filter(|value| !value.is_empty())
                .map(str::to_owned)
                .ok_or_else(|| {
                    srec_core::CoreError::Validation(format!("No {what} specified for strm"))
                })
        };
        let dest_template = required(&config.destination, "destination directory")?;
        let content_template = required(&config.content, "link content")?;

        let reference_ms = config.time_anchor.reference_time(input).as_millisecond();
        let dest_dir = PathBuf::from(input.expand_placeholders(&dest_template, Some(reference_ms)));
        let content_template =
            pipeline_common::expand_path_template_at(&content_template, Some(reference_ms));
        debug!(
            destination = %dest_dir.display(),
            time_anchor = ?config.time_anchor,
            "Strm: expanded destination"
        );

        // How many videos and audio files have each name.
        let mut same_names: HashMap<String, (usize, usize)> = HashMap::new();
        for path in &input.inputs {
            match FileKind::of_path(path) {
                FileKind::Video => same_names.entry(name_key(path)).or_default().0 += 1,
                FileKind::Audio => same_names.entry(name_key(path)).or_default().1 += 1,
                _ => {}
            }
        }

        let mut links: Vec<(&String, PathBuf)> = Vec::new();
        let mut companions: Vec<(&String, PathBuf)> = Vec::new();
        let mut failed_inputs: Vec<(String, String)> = Vec::new();
        let mut skipped_inputs: Vec<SkippedInput> = Vec::new();
        for path in &input.inputs {
            let kind = FileKind::of_path(path);
            let is_media = matches!(kind, FileKind::Video | FileKind::Audio);
            let is_companion = config.copy_companions && COMPANION_KINDS.contains(&kind);
            if !is_media && !is_companion {
                skipped_inputs.push(SkippedInput::new(
                    path.as_str(),
                    SkipReason::WrongKind,
                    true,
                ));
                continue;
            }
            let source = Path::new(path);
            let Some(file_name) = source.file_name() else {
                failed_inputs.push((path.clone(), format!("Input has no file name: {path}")));
                continue;
            };
            if !is_media {
                companions.push((path, dest_dir.join(file_name)));
                continue;
            }
            let (videos, audios) = same_names.get(&name_key(path)).copied().unwrap_or_default();
            if kind == FileKind::Audio && videos > 0 {
                skipped_inputs.push(SkippedInput::new(
                    path.as_str(),
                    SkipReason::SameNameVideo,
                    true,
                ));
                continue;
            }
            let linked = if videos > 0 { videos } else { audios };
            let strm_path = if linked > 1 {
                let mut name = file_name.to_owned();
                name.push(".strm");
                dest_dir.join(name)
            } else {
                dest_dir.join(file_name).with_extension("strm")
            };
            links.push((path, strm_path));
        }

        let signer = if links.is_empty() {
            None
        } else {
            link_signer(&content_template).await?
        };
        let mut signed = 0_usize;

        let mut batch = OutputBatch::new(&input.inputs, ctx);
        let mut items_produced = Vec::with_capacity(links.len() + companions.len());
        let mut succeeded_inputs = Vec::with_capacity(links.len() + companions.len());

        if !links.is_empty() || !companions.is_empty() {
            srec_core::utils::fs::ensure_dir_all_with_op(
                "creating strm destination directory",
                &dest_dir,
            )
            .await?;
        }

        for (path, strm_path) in links {
            let mut link = link_for(&content_template, input, Path::new(path));
            if link.trim().is_empty() {
                failed_inputs.push((path.clone(), "Link content expanded to nothing".to_string()));
                continue;
            }
            if let Some(with_signature) = signer.as_ref().and_then(|signer| signer.sign(&link)) {
                link = with_signature;
                signed += 1;
            }
            // Staging refuses a second input with the same file name, from
            // another folder: both would name one `.strm` file.
            let temp = batch.stage(&strm_path, true).await?;
            fs::write(&temp, link.as_bytes())
                .await
                .map_err(|e| srec_core::CoreError::io_path("writing strm file", &temp, e))?;
            // The link may carry an access token, so only the path is logged.
            ctx.info(format!("Writing {}", strm_path.display()));
            items_produced.push(strm_path.to_string_lossy().into_owned());
            succeeded_inputs.push(path.clone());
        }

        if let Some(signer) = signer.as_ref().filter(|_| signed > 0) {
            ctx.info(format!("Signed {signed} link(s) for {}", signer.server_url));
        }

        for (path, dest) in companions {
            if ctx.cancellation_token.is_cancelled() {
                return Err(srec_core::CoreError::PipelineError(
                    "Strm cancelled".to_string(),
                ));
            }
            let source = Path::new(path);
            if is_same_file(source, &dest).await {
                ctx.info(format!("{path} is already in the destination"));
                succeeded_inputs.push(path.clone());
                continue;
            }
            let temp = batch.stage(&dest, true).await?;
            match fs::copy(source, &temp).await {
                // The batch publishes complete files only, and an empty
                // thumbnail or chat file is of no use to a media server.
                Ok(0) => {
                    batch.discard(&temp);
                    ctx.warn(format!("Not copying empty file {path}"));
                    succeeded_inputs.push(path.clone());
                }
                Ok(_) => {
                    ctx.info(format!("Copying {} -> {}", path, dest.display()));
                    items_produced.push(dest.to_string_lossy().into_owned());
                    succeeded_inputs.push(path.clone());
                }
                Err(e) => {
                    batch.discard(&temp);
                    let message = format!("Failed to copy {} to {}: {}", path, dest.display(), e);
                    ctx.error(&message);
                    failed_inputs.push((path.clone(), message));
                }
            }
        }

        batch.commit().await?;

        let failed = |path: &String| failed_inputs.iter().any(|(failed, _)| failed == path);
        let outputs = input
            .inputs
            .iter()
            .filter(|path| !failed(path))
            .cloned()
            .collect();

        Ok(ProcessorOutput {
            outputs,
            duration_secs: start.elapsed().as_secs_f64(),
            metadata: Some(
                serde_json::json!({
                    "destination": dest_dir.to_string_lossy(),
                    "written": items_produced.len(),
                })
                .to_string(),
            ),
            items_produced,
            failed_inputs,
            succeeded_inputs,
            skipped_inputs,
            ..Default::default()
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn link_values_are_inserted_once_and_encoded_only_in_http_links() {
        // A title that looks like a placeholder and a file name with a time
        // token must reach the link as text.
        let input = ProcessorInput {
            platform: Some("bilibili".to_string()),
            ..ProcessorInput::new(Vec::new(), Vec::new(), "id-1", "session-1")
                .with_streamer_name("主播 A")
                .with_session_title("{filename} 100%")
        };
        let media = Path::new("/rec/part %Y 1.final.mp4");
        let template = "/{platform}/{streamer}/{title}/{stem}.{ext}?f={filename}&{unknown}{{ext}}";

        assert_eq!(
            link_for(&format!("/mnt{template}"), &input, media),
            "/mnt/bilibili/主播 A/{filename} 100%/part %Y 1.final.mp4?f=part %Y 1.final.mp4&{unknown}{mp4}"
        );
        assert_eq!(
            link_for(&format!("HTTPS://host{template}"), &input, media),
            "HTTPS://host/bilibili/%E4%B8%BB%E6%92%AD%20A/%7Bfilename%7D%20100%25/part%20%25Y%201.final.mp4?f=part%20%25Y%201.final.mp4&{unknown}{mp4}"
        );
    }
}
