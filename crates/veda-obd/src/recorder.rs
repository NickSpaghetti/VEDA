//! Crash-safe incremental CSV recorder for `veda live`.
//!
//! Flushes after every written frame and periodically calls `sync_data()` so unexpected
//! power loss, USB disconnects, or `Ctrl-C` never corrupt previously captured samples.

use std::fs::{File, OpenOptions};
use std::io::{BufWriter, Write};
use std::path::Path;

use crate::error::ObdError;
use crate::replay::{LiveChannelSpec, LiveSampleFrame};

/// Incremental, crash-safe CSV recorder compatible with `veda_core::parse_csv`.
#[derive(Debug)]
pub struct CrashSafeCsvRecorder {
    writer: BufWriter<File>,
    channels: Vec<LiveChannelSpec>,
    frames_written: usize,
    sync_every: usize,
}

impl CrashSafeCsvRecorder {
    /// Creates or truncates `path`, writes the canonical CSV header (`Time (s),...`),
    /// and flushes immediately.
    ///
    /// # Errors
    /// Returns [`ObdError::Io`] if creating or writing the file fails.
    pub fn create<P: AsRef<Path>>(
        path: P,
        channels: Vec<LiveChannelSpec>,
    ) -> Result<Self, ObdError> {
        let file = OpenOptions::new()
            .create(true)
            .write(true)
            .truncate(true)
            .open(path)?;
        let mut writer = BufWriter::new(file);

        writer.write_all(b"Time (s)")?;
        for ch in &channels {
            writer.write_all(b",")?;
            write_csv_cell(&mut writer, &ch.csv_header())?;
        }
        writer.write_all(b"\n")?;
        writer.flush()?;

        Ok(Self {
            writer,
            channels,
            frames_written: 0,
            sync_every: 10,
        })
    }

    /// Appends one [`LiveSampleFrame`] and flushes immediately to disk.
    ///
    /// # Errors
    /// Returns [`ObdError::Io`] if writing or flushing fails.
    pub fn write_frame(&mut self, frame: &LiveSampleFrame) -> Result<(), ObdError> {
        #[allow(clippy::cast_precision_loss)]
        let seconds = (frame.timestamp_ms as f64) / 1000.0;
        write!(self.writer, "{seconds:.3}")?;
        for ch in &self.channels {
            self.writer.write_all(b",")?;
            if let Some(v) = frame.values.get(&ch.name)
                && v.is_finite()
            {
                write!(self.writer, "{v:.3}")?;
            }
        }
        self.writer.write_all(b"\n")?;
        self.writer.flush()?;

        self.frames_written = self.frames_written.saturating_add(1);
        if self.frames_written.is_multiple_of(self.sync_every) {
            let _ = self.writer.get_ref().sync_data();
        }
        Ok(())
    }

    /// Returns the total number of frames flushed so far.
    #[must_use]
    pub const fn frames_written(&self) -> usize {
        self.frames_written
    }

    /// Flushes and fsyncs the underlying file cleanly on shutdown.
    ///
    /// # Errors
    /// Returns [`ObdError::Io`] if the final flush or sync fails.
    pub fn finish(mut self) -> Result<usize, ObdError> {
        self.writer.flush()?;
        self.writer.get_ref().sync_data()?;
        Ok(self.frames_written)
    }
}

fn write_csv_cell<W: Write>(w: &mut W, s: &str) -> std::io::Result<()> {
    if s.contains(',') || s.contains('"') || s.contains('\n') {
        w.write_all(b"\"")?;
        for ch in s.chars() {
            if ch == '"' {
                w.write_all(b"\"\"")?;
            } else {
                write!(w, "{ch}")?;
            }
        }
        w.write_all(b"\"")
    } else {
        w.write_all(s.as_bytes())
    }
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeMap;

    use super::CrashSafeCsvRecorder;
    use crate::replay::{LiveChannelSpec, LiveSampleFrame};

    #[test]
    fn recorded_csv_round_trips_through_veda_core_parse_csv() {
        let out_path = std::env::temp_dir().join("veda_obd_recorder_test.csv");
        let channels = vec![
            LiveChannelSpec {
                name: "Engine Speed".to_owned(),
                unit: "rpm".to_owned(),
            },
            LiveChannelSpec {
                name: "Control Module Voltage".to_owned(),
                unit: "V".to_owned(),
            },
        ];

        let mut rec = CrashSafeCsvRecorder::create(&out_path, channels).ok();
        assert!(rec.is_some());
        if let Some(ref mut r) = rec {
            for i in 0..3_u32 {
                let mut values = BTreeMap::new();
                values.insert("Engine Speed".to_owned(), 750.0 + f64::from(i) * 100.0);
                values.insert("Control Module Voltage".to_owned(), 14.1);
                assert!(
                    r.write_frame(&LiveSampleFrame {
                        timestamp_ms: u64::from(i) * 500,
                        values,
                    })
                    .is_ok()
                );
            }
        }
        let count = rec.and_then(|r| r.finish().ok());
        assert_eq!(count, Some(3));

        let csv_bytes = std::fs::read(&out_path).unwrap_or_default();
        let _ = std::fs::remove_file(&out_path);
        let parsed = veda_core::parse_csv(csv_bytes.as_slice()).ok();
        assert!(parsed.is_some());
        if let Some(session) = parsed {
            assert_eq!(session.frame_count(), 3);
            assert_eq!(session.channels().len(), 2);
        }
    }
}
