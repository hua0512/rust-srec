use std::sync::Arc;

use hls::HlsData;
use pipeline_common::{ChannelSpec, Pipeline, PipelineConfig, PipelineProvider, StreamerContext};

use crate::operators::{DefragmentOperator, SegmentLimiterOperator, SegmentSplitOperator};

/// Payload budget for each HLS/DASH channel. At 25 Mbit/s this holds about
/// ten seconds of media per queue. A larger segment takes the entire budget
/// and passes intact. Processed recordings use independent input and output
/// budgets so a slow writer can drain while downloaders wait.
pub const DEFAULT_CHANNEL_BUDGET_BYTES: usize = 32 * 1024 * 1024;

#[derive(Debug, Clone)]
pub struct HlsPipelineConfig {
    pub defragment: bool,
    pub split_segments: bool,
    pub segment_limiter: bool,
}

impl Default for HlsPipelineConfig {
    fn default() -> Self {
        Self {
            defragment: true,
            split_segments: true,
            segment_limiter: true,
        }
    }
}

/// Processes HLS items in download order.
///
/// Input from mesio already pairs every fMP4 init with the media it governs:
/// an init is emitted once per distinct EXT-X-MAP, immediately before its first
/// media, and is never followed directly by an end marker or another init.
/// Media is never emitted ahead of its init. `DefragmentOperator` enforces the
/// same pairing for producers that do not make these guarantees.
pub struct HlsPipeline {
    context: Arc<StreamerContext>,
    config: HlsPipelineConfig,
    common_config: PipelineConfig,
}

impl HlsPipeline {
    pub fn channel_spec(item_capacity: usize) -> ChannelSpec<HlsData> {
        ChannelSpec::bytes(DEFAULT_CHANNEL_BUDGET_BYTES, HlsData::size)
            .with_item_capacity(item_capacity)
    }
}

impl PipelineProvider for HlsPipeline {
    type Item = HlsData;
    type Config = HlsPipelineConfig;

    fn with_config(
        context: Arc<StreamerContext>,
        common_config: &PipelineConfig,
        config: Self::Config,
    ) -> Self {
        Self {
            context,
            config,
            common_config: common_config.clone(),
        }
    }

    fn build_pipeline(&self) -> Pipeline<Self::Item> {
        let mut sync_pipeline = pipeline_common::Pipeline::new(self.context.clone());

        if self.config.defragment {
            sync_pipeline =
                sync_pipeline.add_processor(DefragmentOperator::new(self.context.clone()));
        }

        if self.config.split_segments {
            sync_pipeline =
                sync_pipeline.add_processor(SegmentSplitOperator::new(self.context.clone()));
        }

        if self.config.segment_limiter || self.context.manual_split.is_some() {
            sync_pipeline = sync_pipeline.add_processor(SegmentLimiterOperator::new(
                self.config
                    .segment_limiter
                    .then_some(self.common_config.max_duration)
                    .flatten(),
                self.config
                    .segment_limiter
                    .then_some(self.common_config.max_file_size),
            ));
        }

        sync_pipeline
    }
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use bytes::Bytes;
    use hls::{MediaSegment, SplitReason};
    use pipeline_common::{SpawnedPipeline, passthrough_channel, spawn_pipeline};
    use tokio::time::timeout;
    use tokio_util::sync::CancellationToken;

    use super::*;
    use crate::test_support::{INIT, MEDIA0, MEDIA1, init, media};

    #[tokio::test]
    async fn stalled_raw_recording_backpressures_before_item_slots_run_out() {
        let (tx, mut rx) = passthrough_channel(HlsPipeline::channel_spec(64));
        let chunk = Bytes::from(vec![0u8; 2 * 1024 * 1024]);
        let segment = |len| HlsData::ts(MediaSegment::empty(), chunk.slice(..len));
        timeout(Duration::from_secs(5), async {
            for _ in 0..16 {
                tx.send(Ok(segment(chunk.len()))).await.unwrap();
            }
            // With 32 MiB queued, even a single TS packet must wait.
            let send = tx.send(Ok(segment(188)));
            tokio::pin!(send);
            tokio::select! {
                biased;
                result = &mut send => panic!("send completed with the byte budget full: {result:?}"),
                () = std::future::ready(()) => {}
            }
            rx.recv().await.unwrap().unwrap();
            send.await.unwrap();
            // The freed 2 MiB fits more than one small item.
            tx.send(Ok(segment(188))).await.unwrap();
        })
        .await
        .unwrap();
    }

    #[tokio::test]
    async fn oversized_fragment_drains_between_its_init_and_following_media() {
        // Pad a real fragment with an MP4 free box so it must cross each
        // channel alone, even though defragment emits init and media together.
        let mut data = vec![0; DEFAULT_CHANNEL_BUDGET_BYTES + 1];
        let (fragment, padding) = data.split_at_mut(MEDIA0.len());
        fragment.copy_from_slice(MEDIA0);
        let size = padding.len() as u32;
        padding[..4].copy_from_slice(&size.to_be_bytes());
        padding[4..8].copy_from_slice(b"free");
        let data = Bytes::from(data);
        let pipeline = HlsPipeline::with_config(
            StreamerContext::arc_new(CancellationToken::new()),
            &PipelineConfig::default(),
            HlsPipelineConfig::default(),
        )
        .build_pipeline();
        let SpawnedPipeline {
            input_tx,
            mut output_rx,
            task,
        } = spawn_pipeline(pipeline, HlsPipeline::channel_spec(8));

        timeout(Duration::from_secs(5), async {
            // Leave the receiver idle until the producer has queued the tail.
            for item in [
                init(INIT),
                HlsData::mp4_segment(MediaSegment::empty(), data.clone()),
                media(MEDIA1),
                HlsData::end_marker_with_reason(SplitReason::EndOfStream),
            ] {
                input_tx.send(Ok(item)).await.unwrap();
            }
            drop(input_tx);
            for expected in [INIT, data.as_ref(), MEDIA1] {
                let item = output_rx.recv().await.unwrap().unwrap();
                assert!(item.data().is_some_and(|bytes| bytes.as_ref() == expected));
            }
            assert!(matches!(
                output_rx.recv().await,
                Some(Ok(HlsData::EndMarker(Some(SplitReason::EndOfStream))))
            ));
            assert!(output_rx.recv().await.is_none());
            task.await.unwrap().unwrap();
        })
        .await
        .unwrap();
    }
}
