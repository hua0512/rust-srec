//! Joins the chat files of merged parts, so that the merged video has one that
//! fits it.

use std::ops::Range;
use std::path::{Path, PathBuf};
use std::time::Duration;

use danmaku::{JoinPart, JoinReport, join_xml_files};
use srec_core::CoreResult as Result;
use srec_core::domain::processor::{FileKind, PipelineInputManifest, parts_of_danmu};

use super::super::outputs::OutputBatch;
use super::super::paths::{
    CasePolicy, remux_command_path as make_absolute, remux_comparison_key as comparison_key,
    spelling_equal,
};

/// The parts of a merged video.
pub(super) struct Parts<'a> {
    pub videos: &'a [String],
    /// How long each part is in the merged video, in seconds, as far as known.
    pub durations: &'a [Option<f64>],
    pub manifest: Option<&'a PipelineInputManifest>,
}

/// The chat files to join, in the order of their parts.
pub(super) struct ChatJoin {
    pub sources: Vec<String>,
    parts: Vec<JoinPart>,
}

impl ChatJoin {
    /// Finds the files among `companions` that hold the chat of `parts`. Fails
    /// with the reason when it is not known where a part starts.
    pub fn plan(
        parts: &Parts<'_>,
        companions: &[String],
    ) -> std::result::Result<Option<Self>, String> {
        let chats: Vec<String> = companions
            .iter()
            .filter(|path| FileKind::of_path(path) == FileKind::Chat)
            .cloned()
            .collect();
        let mut placed: Vec<(Range<usize>, String)> =
            parts_of_danmu(parts.manifest, parts.videos, &chats)
                .into_iter()
                .zip(chats)
                .filter_map(|(part, chat)| Some((part?, chat)))
                .collect();
        placed.sort_by_key(|(part, _)| part.start);
        if placed.is_empty() {
            return Ok(None);
        }

        // Where each part starts and, as the last entry, where the video ends.
        let mut starts = vec![Some(Duration::ZERO)];
        for index in 0..parts.videos.len() {
            let start = starts[index].and_then(|start| {
                let duration = parts.durations.get(index).copied().flatten()?;
                start.checked_add(Duration::try_from_secs_f64(duration).ok()?)
            });
            starts.push(start);
        }
        let mut sources = Vec::with_capacity(placed.len());
        let mut joined = Vec::with_capacity(placed.len());
        for (part, chat) in placed {
            let Some(start) = starts[part.start] else {
                return Err(format!(
                    "the length of the video parts before {} is not known",
                    parts.videos[part.start]
                ));
            };
            let is_last = part.end == parts.videos.len();
            joined.push(JoinPart {
                path: PathBuf::from(&chat),
                start,
                end: starts[part.end].filter(|_| !is_last),
            });
            sources.push(chat);
        }
        Ok(Some(Self {
            sources,
            parts: joined,
        }))
    }

    /// Adds the joined file to `batch`, which keeps only its other files if
    /// this fails.
    pub async fn stage(
        self,
        batch: &mut OutputBatch,
        output: &Path,
        overwrite: bool,
    ) -> Result<JoinReport> {
        let staged = batch.stage(output, overwrite).await?;
        let target = staged.clone();
        let joined = tokio::task::spawn_blocking(move || join_xml_files(&self.parts, &target))
            .await
            .map_err(|error| {
                srec_core::CoreError::PipelineError(format!("Joining the chat failed: {error}"))
            })
            .and_then(|joined| {
                joined.map_err(|error| srec_core::CoreError::PipelineError(error.to_string()))
            });
        if joined.is_err() {
            batch.discard(&staged);
        }
        joined
    }
}

/// Where the joined chat of `video` goes: next to it with the same name, which
/// is how players find it, or with `_merged` after the name when that is the
/// chat file of a part.
pub(super) async fn output_path(
    video: &Path,
    inputs: &[String],
    manifest: Option<&PipelineInputManifest>,
) -> PathBuf {
    let output = video.with_extension("xml");
    let key = comparison_key(&output.to_string_lossy()).await;
    let recorded = manifest
        .into_iter()
        .flat_map(PipelineInputManifest::danmu_inputs);
    for path in inputs.iter().map(String::as_str).chain(recorded) {
        if FileKind::of_path(path) != FileKind::Chat {
            continue;
        }
        let taken = comparison_key(&make_absolute(path).await).await;
        if spelling_equal(&key, &taken, CasePolicy::WindowsAndMacOs) {
            let stem = video.file_stem().unwrap_or_default().to_string_lossy();
            return video.with_file_name(format!("{stem}_merged.xml"));
        }
    }
    output
}
