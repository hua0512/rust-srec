use std::collections::{BTreeMap, HashMap, HashSet};
use std::ffi::OsString;
use std::io::ErrorKind;
use std::path::{Path, PathBuf};

use srec_core::domain::processor::FileKind;
use srec_core::utils::fs::path_dedup_key;
use tracing::{debug, warn};

use crate::manifest::{ManifestScope, ManifestSegment, PipelineInputManifest};

/// Flatten `segments` into the DAG's input list and build the manifest that
/// records which files belong to which segment.
///
/// Inputs are every video path in segment order followed by every other path,
/// so `{input}` in an execute step and the first input of any processor is the
/// first recording. Pairing is delivered through the manifest, which is stored
/// on the DAG row; nothing is written next to the recordings.
pub(super) fn build_pipeline_inputs(
    session_id: &str,
    streamer_id: &str,
    scope: ManifestScope,
    segments: Vec<ManifestSegment>,
) -> (Vec<String>, PipelineInputManifest) {
    let manifest = PipelineInputManifest::new(session_id, streamer_id, scope, segments);
    let (paired_videos, paired_others): (Vec<&str>, Vec<&str>) = manifest
        .paired_inputs()
        .partition(|path| FileKind::of_path(path) == FileKind::Video);
    let inputs = manifest
        .video_inputs()
        .chain(paired_videos)
        .chain(manifest.danmu_inputs())
        .chain(paired_others)
        .map(str::to_owned)
        .collect();
    (inputs, manifest)
}

/// Reduce every segment with an entry in `completed` to the files its paired
/// DAG left: a file the DAG deleted or moved away is dropped, whether it was
/// one of its inputs or its outputs, and so is a paired output that is one of
/// those inputs or a plain copy of one, which later steps would otherwise
/// handle twice.
///
/// Other segments stay as collected. Nothing accounts for a file missing from
/// them, so the step that needs it has to fail.
pub(super) async fn settle_paired_segments(
    segments: &mut [ManifestSegment],
    completed: &BTreeMap<u32, Vec<PathBuf>>,
) {
    for segment in segments {
        if !completed.contains_key(&segment.segment_index) {
            continue;
        }

        let mut seen = HashSet::new();
        let mut sizes: HashMap<OsString, u64> = HashMap::new();
        for lane in [&mut segment.video, &mut segment.danmu] {
            let mut present = Vec::with_capacity(lane.len());
            for path in lane.drain(..) {
                match tokio::fs::metadata(&path).await {
                    Ok(metadata) => {
                        if let Some(name) = Path::new(&path).file_name() {
                            sizes.insert(name.to_owned(), metadata.len());
                        }
                    }
                    Err(error) if error.kind() == ErrorKind::NotFound => {
                        debug!(%path, segment_index = segment.segment_index, "Paired pipeline removed this input");
                        continue;
                    }
                    Err(error) => {
                        warn!(%path, %error, "Could not check a session input; keeping it");
                    }
                }
                seen.insert(path_dedup_key(&path));
                present.push(path);
            }
            *lane = present;
        }

        let mut made = Vec::with_capacity(segment.paired.len());
        for path in segment.paired.drain(..) {
            if !seen.insert(path_dedup_key(&path)) {
                continue;
            }
            let size = match tokio::fs::metadata(&path).await {
                Ok(metadata) => Some(metadata.len()),
                Err(error) if error.kind() == ErrorKind::NotFound => {
                    debug!(%path, segment_index = segment.segment_index, "Paired pipeline left no such file");
                    continue;
                }
                Err(error) => {
                    warn!(%path, %error, "Could not check a paired output; keeping it");
                    None
                }
            };
            let copied_input = Path::new(&path)
                .file_name()
                .and_then(|name| sizes.get(name).copied());
            if size.is_some() && size == copied_input {
                continue;
            }
            made.push(path);
        }
        segment.paired = made;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn a_paired_segment_is_reduced_to_the_files_its_pipeline_left() {
        let dir = tempfile::tempdir().unwrap();
        let path = |name: &str| dir.path().join(name).to_string_lossy().into_owned();
        std::fs::create_dir(dir.path().join("archive")).unwrap();
        for (name, content) in [
            ("kept.mp4", "recording"),
            ("archive/kept.mp4", "recording"),
            ("kept_burnin.mp4", "burned"),
            ("archive/kept.xml", "converted elsewhere"),
            ("kept.xml", "chat"),
            ("archive/moved.mp4", "recording"),
        ] {
            std::fs::write(dir.path().join(name), content).unwrap();
        }
        let segment = |segment_index, video: &str, paired: &[&str]| ManifestSegment {
            segment_index,
            video: vec![path(&format!("{video}.mp4"))],
            danmu: vec![path(&format!("{video}.xml"))],
            paired: paired.iter().map(|name| path(name)).collect(),
        };
        let mut segments = vec![
            segment(
                0,
                "kept",
                &[
                    "kept_burnin.mp4",
                    "kept_uploaded_and_deleted.mp4",
                    "kept.mp4",
                    "archive/kept.mp4",
                    "archive/kept.xml",
                ],
            ),
            segment(1, "moved", &["archive/moved.mp4"]),
            segment(2, "missing", &[]),
        ];
        // The third segment's paired pipeline failed or never ran.
        let completed = BTreeMap::from([(0, Vec::new()), (1, Vec::new())]);

        settle_paired_segments(&mut segments, &completed).await;

        let (inputs, _) = build_pipeline_inputs("s", "st", ManifestScope::Session, segments);
        assert_eq!(
            inputs,
            [
                "kept.mp4",
                "missing.mp4",
                "kept_burnin.mp4",
                "archive/moved.mp4",
                "kept.xml",
                "missing.xml",
                "archive/kept.xml",
            ]
            .map(path)
        );
    }
}
