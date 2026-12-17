//! Content-addressed SHA-256 blob storage for raw and normalized telemetry.
//!
//! Stores raw `.TC`/`.CSV` recordings and normalized columnar JSON payloads
//! under `<root>/<sha256[0..2]>/<sha256>.bin` with atomic writes and strict
//! size bounds so SQLite/PostgreSQL never stores one-row-per-sample telemetry.

use std::error::Error;
use std::fmt::{self, Write as _};
use std::fs::{self, File};
use std::io::{self, Read, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

use sha2::{Digest, Sha256};

/// Maximum blob payload size accepted by [`BlobStore`], set to 128 MiB.
pub const MAX_BLOB_BYTES: usize = 128 * 1024 * 1024;

static TEMP_SEQ: AtomicU64 = AtomicU64::new(0);

/// Concrete error type returned by [`BlobStore`] operations.
#[derive(Debug)]
pub enum BlobError {
    /// Filesystem I/O failure.
    Io {
        /// Path associated with the failure.
        path: PathBuf,
        /// Underlying OS error.
        source: io::Error,
    },
    /// Payload exceeded [`MAX_BLOB_BYTES`].
    TooLarge {
        /// Actual byte length.
        actual: usize,
        /// Maximum permitted byte length.
        max_bytes: usize,
    },
    /// Invalid SHA-256 hex digest passed to [`BlobStore::get`].
    InvalidDigest {
        /// Rejected digest string.
        digest: String,
    },
}

impl fmt::Display for BlobError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Io { path, source } => {
                write!(f, "blob I/O error at {}: {source}", path.display())
            }
            Self::TooLarge { actual, max_bytes } => {
                write!(f, "blob size {actual} exceeds limit of {max_bytes} bytes")
            }
            Self::InvalidDigest { digest } => write!(f, "invalid SHA-256 blob digest: {digest}"),
        }
    }
}

impl Error for BlobError {
    fn source(&self) -> Option<&(dyn Error + 'static)> {
        match self {
            Self::Io { source, .. } => Some(source),
            Self::TooLarge { .. } | Self::InvalidDigest { .. } => None,
        }
    }
}

/// Metadata returned when storing a content-addressed telemetry blob.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StoredBlob {
    /// Lowercase 64-character SHA-256 hex digest.
    pub sha256: String,
    /// Payload size in bytes.
    pub byte_size: u64,
    /// Relative storage path under the blob root, formatted as `<xx>/<sha256>.bin`.
    pub relative_path: String,
    /// Whether this write created a new blob; `false` when deduplicated.
    pub created: bool,
}

/// Content-addressed local filesystem blob store.
#[derive(Debug, Clone)]
pub struct BlobStore {
    root: PathBuf,
}

impl BlobStore {
    /// Creates a new [`BlobStore`] rooted at `root`.
    #[must_use]
    pub fn new(root: impl Into<PathBuf>) -> Self {
        Self { root: root.into() }
    }

    /// Resolves the default blob storage root from `VEDA_BLOB_DIR` or `storage/app/blobs`.
    #[must_use]
    pub fn from_env() -> Self {
        let dir = std::env::var_os(crate::routes::env_keys::VEDA_BLOB_DIR)
            .filter(|v| !v.is_empty())
            .map_or_else(|| PathBuf::from("storage/app/blobs"), PathBuf::from);
        Self::new(dir)
    }

    /// Returns the filesystem root directory of this store.
    #[must_use]
    pub fn root(&self) -> &Path {
        &self.root
    }

    /// Computes the lowercase SHA-256 hex digest of `bytes`.
    #[must_use]
    pub fn sha256_hex(bytes: &[u8]) -> String {
        let digest = Sha256::digest(bytes);
        let mut out = String::with_capacity(64);
        for byte in digest {
            let _ = write!(out, "{byte:02x}");
        }
        out
    }

    /// Stores `bytes` under its SHA-256 digest, deduplicating identical payloads.
    ///
    /// # Errors
    ///
    /// Returns [`BlobError::TooLarge`] if `bytes.len() > MAX_BLOB_BYTES`, or
    /// [`BlobError::Io`] if directory creation or atomic write fails.
    pub fn put(&self, bytes: &[u8]) -> Result<StoredBlob, BlobError> {
        if bytes.len() > MAX_BLOB_BYTES {
            return Err(BlobError::TooLarge {
                actual: bytes.len(),
                max_bytes: MAX_BLOB_BYTES,
            });
        }

        let sha256 = Self::sha256_hex(bytes);
        let prefix = &sha256[..2];
        let relative_path = format!("{prefix}/{sha256}.bin");
        let shard_dir = self.root.join(prefix);
        let final_path = shard_dir.join(format!("{sha256}.bin"));
        let byte_size = u64::try_from(bytes.len()).unwrap_or(u64::MAX);

        if final_path.is_file() {
            return Ok(StoredBlob {
                sha256,
                byte_size,
                relative_path,
                created: false,
            });
        }

        fs::create_dir_all(&shard_dir).map_err(|source| BlobError::Io {
            path: shard_dir.clone(),
            source,
        })?;

        let seq = TEMP_SEQ.fetch_add(1, Ordering::Relaxed);
        let tmp_path = shard_dir.join(format!(".{sha256}.{}.{seq}.tmp", std::process::id()));
        {
            let mut tmp = File::create(&tmp_path).map_err(|source| BlobError::Io {
                path: tmp_path.clone(),
                source,
            })?;
            tmp.write_all(bytes).map_err(|source| BlobError::Io {
                path: tmp_path.clone(),
                source,
            })?;
            tmp.sync_all().map_err(|source| BlobError::Io {
                path: tmp_path.clone(),
                source,
            })?;
        }
        fs::rename(&tmp_path, &final_path).map_err(|source| BlobError::Io {
            path: final_path,
            source,
        })?;

        Ok(StoredBlob {
            sha256,
            byte_size,
            relative_path,
            created: true,
        })
    }

    /// Reads the blob identified by `sha256` with strict digest validation and size bounds.
    ///
    /// # Errors
    ///
    /// Returns [`BlobError::InvalidDigest`] if `sha256` is not a 64-char hex digest,
    /// [`BlobError::TooLarge`] if the stored file exceeds [`MAX_BLOB_BYTES`], or
    /// [`BlobError::Io`] on read failure.
    pub fn get(&self, sha256: &str) -> Result<Vec<u8>, BlobError> {
        if !is_valid_sha256(sha256) {
            return Err(BlobError::InvalidDigest {
                digest: sha256.to_owned(),
            });
        }
        let path = self.root.join(&sha256[..2]).join(format!("{sha256}.bin"));
        let file = File::open(&path).map_err(|source| BlobError::Io {
            path: path.clone(),
            source,
        })?;
        let limit = u64::try_from(MAX_BLOB_BYTES).unwrap_or(u64::MAX);
        let mut buf = Vec::new();
        let read = file
            .take(limit.saturating_add(1))
            .read_to_end(&mut buf)
            .map_err(|source| BlobError::Io { path, source })?;
        if read > MAX_BLOB_BYTES {
            return Err(BlobError::TooLarge {
                actual: read,
                max_bytes: MAX_BLOB_BYTES,
            });
        }
        Ok(buf)
    }
}

fn is_valid_sha256(s: &str) -> bool {
    s.len() == 64 && s.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
}
