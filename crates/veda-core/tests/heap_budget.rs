#![forbid(unsafe_code)]

//! Heap-budget verification for a 50,000-frame, 40-channel columnar `Session`.
//!
//! Runs in its own integration test binary so `dhat::Alloc` tracks allocations
//! deterministically without interference from other tests.

use veda_core::{
    CategoricalColumn, Channel, ChannelId, ModelError, Session, SessionMetadata, SourceFormat,
    Unit, VehicleProtocol,
};

#[global_allocator]
static ALLOC: dhat::Alloc = dhat::Alloc;

const FRAME_COUNT: usize = 50_000;
const NUMERIC_CHANNELS: usize = 36;
const CATEGORICAL_CHANNELS: usize = 4;

// Raw payload is ~15.4 MB across 50,000 frames: 36 Option<f32> channels,
// 4 Option<u16> channels, and 1 u32 timestamp column. Budget leaves metadata
// headroom while catching per-frame allocation regressions.
const MAX_PEAK_HEAP_BYTES: usize = 18_000_000;
const MAX_TOTAL_ALLOCATIONS: u64 = 512;

#[test]
fn fifty_thousand_frame_forty_channel_session_fits_low_ram_budget() -> Result<(), ModelError> {
    let _profiler = dhat::Profiler::builder().testing().build();

    let mut timestamps_ms = Vec::with_capacity(FRAME_COUNT);
    for i in 0..FRAME_COUNT {
        let ts = u32::try_from(i.saturating_mul(100)).unwrap_or(u32::MAX);
        timestamps_ms.push(ts);
    }

    let mut session = Session::with_channel_capacity(
        SessionMetadata::new(SourceFormat::Csv, VehicleProtocol::Obd2),
        timestamps_ms,
        NUMERIC_CHANNELS + CATEGORICAL_CHANNELS,
    );

    for ch_idx in 0..NUMERIC_CHANNELS {
        let id = ChannelId::new(&format!("num_ch_{ch_idx:02}"))?;
        let mut values = Vec::with_capacity(FRAME_COUNT);
        for frame in 0..FRAME_COUNT {
            if frame < 10 {
                values.push(None);
            } else {
                #[expect(
                    clippy::cast_precision_loss,
                    reason = "synthetic telemetry fixture values do not require exact f32 integer precision"
                )]
                let sample = (frame % 1_000) as f32 * 0.1;
                values.push(Some(sample));
            }
        }
        session.add_channel(Channel::numeric(id, "Numeric Channel", Unit::Kpa, values))?;
    }

    let loop_modes = ["OL", "CL", "DFCO"];
    for ch_idx in 0..CATEGORICAL_CHANNELS {
        let id = ChannelId::new(&format!("cat_ch_{ch_idx:02}"))?;
        let mut col = CategoricalColumn::with_capacity(FRAME_COUNT);
        for frame in 0..FRAME_COUNT {
            if frame < 10 {
                col.push(None)?;
            } else {
                col.push(Some(loop_modes[frame % loop_modes.len()]))?;
            }
        }
        session.add_channel(Channel::categorical(id, "Categorical Channel", col))?;
    }

    assert_eq!(session.frame_count(), FRAME_COUNT);
    assert_eq!(
        session.channels().len(),
        NUMERIC_CHANNELS + CATEGORICAL_CHANNELS
    );

    let stats = dhat::HeapStats::get();
    dhat::assert!(
        stats.max_bytes <= MAX_PEAK_HEAP_BYTES,
        "peak heap {} bytes exceeded budget {} bytes",
        stats.max_bytes,
        MAX_PEAK_HEAP_BYTES
    );
    dhat::assert!(
        stats.total_blocks <= MAX_TOTAL_ALLOCATIONS,
        "total allocations {} exceeded budget {}",
        stats.total_blocks,
        MAX_TOTAL_ALLOCATIONS
    );

    drop(session);
    Ok(())
}
