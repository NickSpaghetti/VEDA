//! Largest-Triangle-Three-Buckets (LTTB) viewport downsampling for charts.
//!
//! [`downsample_lttb`] reduces dense time-series channels (for example 50,000+
//! samples) down to viewport density (about 1,500 points) in a single O(N) pass
//! while preserving visual peaks, troughs, and endpoints for 60 FPS mobile and
//! terminal rendering.
//!
//! # Examples
//!
//! ```
//! use veda_core::{DownsampledPoint, FrameIndex, downsample_lttb};
//!
//! let points: Vec<DownsampledPoint> = (0..100)
//!     .map(|i| DownsampledPoint {
//!         frame: FrameIndex::new(i),
//!         x: i as f64,
//!         y: if i == 50 { 100.0 } else { 1.0 },
//!     })
//!     .collect();
//!
//! let reduced = downsample_lttb(&points, 12);
//! assert_eq!(reduced.len(), 12);
//! assert!(reduced.iter().any(|p| p.frame == FrameIndex::new(50)));
//! ```

use serde::{Deserialize, Serialize};

use crate::channel::ChannelValues;
use crate::frame::FrameIndex;
use crate::session::Session;

/// A single `(frame, x, y)` point preserved by LTTB downsampling.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct DownsampledPoint {
    /// Original zero-based frame index in the source [`Session`].
    pub frame: FrameIndex,
    /// Horizontal coordinate (typically elapsed milliseconds).
    pub x: f64,
    /// Vertical channel value.
    pub y: f64,
}

/// Downsamples `points` to at most `max_points` using LTTB.
///
/// Always retains the first and last point when `max_points >= 2` and
/// `points.len() >= 2`. Returns a copy of `points` when `points.len() <= max_points`.
#[must_use]
pub fn downsample_lttb(points: &[DownsampledPoint], max_points: usize) -> Vec<DownsampledPoint> {
    if max_points == 0 || points.is_empty() {
        return Vec::new();
    }
    if points.len() <= max_points {
        return points.to_vec();
    }
    if max_points == 1 {
        return vec![points[0]];
    }
    if max_points == 2 {
        return vec![points[0], points[points.len() - 1]];
    }

    let n = points.len();
    let mut out = Vec::with_capacity(max_points);
    out.push(points[0]);

    #[expect(
        clippy::cast_precision_loss,
        reason = "bucket step width is an index ratio for LTTB viewport sampling"
    )]
    let bucket_size = (n - 2) as f64 / (max_points - 2) as f64;
    let mut prev_idx = 0usize;

    for bucket in 0..(max_points - 2) {
        #[expect(
            clippy::cast_precision_loss,
            clippy::cast_possible_truncation,
            clippy::cast_sign_loss,
            reason = "bucket indices are non-negative and bounded by points.len()"
        )]
        let range_start = ((bucket as f64 * bucket_size).floor() as usize + 1).min(n - 2);
        #[expect(
            clippy::cast_precision_loss,
            clippy::cast_possible_truncation,
            clippy::cast_sign_loss,
            reason = "bucket indices are non-negative and bounded by points.len()"
        )]
        let range_end = ((((bucket + 1) as f64) * bucket_size).floor() as usize + 1).min(n - 1);

        let next_start = range_end.min(n - 1);
        #[expect(
            clippy::cast_precision_loss,
            clippy::cast_possible_truncation,
            clippy::cast_sign_loss,
            reason = "next bucket indices are non-negative and bounded by points.len()"
        )]
        let next_end = ((((bucket + 2) as f64) * bucket_size).floor() as usize + 1).min(n);

        let (avg_x, avg_y) = average_xy(&points[next_start..next_end]);
        let prev = points[prev_idx];

        let mut best_idx = range_start;
        let mut best_area = -1.0f64;

        let search_end = range_end.max(range_start + 1).min(n - 1);
        for (offset, candidate) in points[range_start..search_end].iter().enumerate() {
            let area = triangle_area_twice(prev.x, prev.y, candidate.x, candidate.y, avg_x, avg_y);
            if area > best_area {
                best_area = area;
                best_idx = range_start + offset;
            }
        }

        out.push(points[best_idx]);
        prev_idx = best_idx;
    }

    out.push(points[n - 1]);
    out
}

/// Extracts finite samples from a numeric channel and downsamples them with LTTB.
///
/// Missing (`None`) samples are skipped so null gaps do not introduce synthetic
/// values. Returns an empty `Vec` if `channel_id` is missing or categorical.
#[must_use]
pub fn downsample_channel(
    session: &Session,
    channel_id: &str,
    max_points: usize,
) -> Vec<DownsampledPoint> {
    let Some(channel) = session.channel_by_str(channel_id) else {
        return Vec::new();
    };
    let ChannelValues::Numeric(vals) = channel.values() else {
        return Vec::new();
    };

    let mut points = Vec::with_capacity(vals.len());
    for (idx, opt) in vals.iter().enumerate() {
        if let Some(v) = opt
            && v.is_finite()
        {
            let frame = FrameIndex::new(idx);
            let x = f64::from(session.timestamp_ms(frame).unwrap_or(0));
            points.push(DownsampledPoint {
                frame,
                x,
                y: f64::from(*v),
            });
        }
    }

    downsample_lttb(&points, max_points)
}

fn average_xy(slice: &[DownsampledPoint]) -> (f64, f64) {
    if slice.is_empty() {
        return (0.0, 0.0);
    }
    let mut sum_x = 0.0f64;
    let mut sum_y = 0.0f64;
    for pt in slice {
        sum_x += pt.x;
        sum_y += pt.y;
    }
    #[expect(
        clippy::cast_precision_loss,
        reason = "slice length fits well within f64 mantissa for telemetry buckets"
    )]
    let count = slice.len() as f64;
    (sum_x / count, sum_y / count)
}

fn triangle_area_twice(ax: f64, ay: f64, bx: f64, by: f64, cx: f64, cy: f64) -> f64 {
    ((ax - cx) * (by - ay) - (ax - bx) * (cy - ay)).abs()
}
