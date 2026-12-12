//! Interactive Studio Dark session launcher, file picker, and bash-style path autocomplete.
//!
//! Allows starting `veda-tui` with no file argument (or pressing `<Space>o` /
//! `:open` anytime) to type a path with `~/` expansion and bash-style `Tab`
//! completion, or browse directories with Neovim keybindings to load `.TC`,
//! `.CSV`, or validated `report.json` files in-process.

use std::env;
use std::fs;
use std::path::{Path, PathBuf};

const MAX_SUGGESTIONS: usize = 50;
const MAX_SUGGESTION_SCAN: usize = 400;
const MAX_DIR_ENTRIES: usize = 2_000;

/// A single entry displayed inside the interactive file picker.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LauncherEntry {
    /// Display name (trailing `/` for directories).
    pub label: String,
    /// Full filesystem path.
    pub path: PathBuf,
    /// `true` when this entry is a directory.
    pub is_dir: bool,
    /// File size in bytes (`0` for directories).
    pub size_bytes: u64,
}

/// A single directory or `.tc`/`.csv`/`.json` path-autocomplete candidate.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PathSuggestion {
    /// Compact display label (directories carry a trailing `/`).
    pub display: String,
    /// Completed path string inserted into the path input when accepted.
    pub full_path: String,
    /// `true` when this candidate is a directory.
    pub is_dir: bool,
}

/// Expands a leading `~` or `~/` to `$HOME` when set.
#[must_use]
pub fn expand_tilde(input: &str) -> String {
    if let Ok(home) = env::var("HOME") {
        if input == "~" {
            return home;
        }
        if let Some(rest) = input.strip_prefix("~/") {
            let trimmed_home = home.trim_end_matches('/');
            return format!("{trimmed_home}/{rest}");
        }
    }
    input.to_owned()
}

/// Suggests matching directories and VEDA files (`.tc`, `.csv`, `.json`) for `raw_input`.
///
/// Dotfiles stay hidden unless the typed filename prefix begins with `.`.
#[must_use]
pub fn suggest_paths(raw_input: &str, base_dir: &Path) -> Vec<PathSuggestion> {
    let trimmed = raw_input.trim_start();
    if trimmed.is_empty() {
        return Vec::new();
    }

    let uses_tilde = trimmed == "~" || trimmed.starts_with("~/");
    let expanded = expand_tilde(trimmed);
    let (dir_to_read, display_prefix, name_prefix) =
        split_dir_and_prefix(&expanded, trimmed, uses_tilde, base_dir);

    let Ok(entries) = fs::read_dir(&dir_to_read) else {
        return Vec::new();
    };

    let show_hidden = name_prefix.starts_with('.');
    let prefix_lower = name_prefix.to_ascii_lowercase();
    let mut suggestions = Vec::new();

    for entry in entries.flatten() {
        if suggestions.len() >= MAX_SUGGESTION_SCAN {
            break;
        }
        let os_name = entry.file_name();
        let Some(name) = os_name.to_str() else {
            continue;
        };
        if !show_hidden && name.starts_with('.') {
            continue;
        }
        if !name.to_ascii_lowercase().starts_with(&prefix_lower) {
            continue;
        }
        let path = entry.path();
        let is_dir = path.is_dir();
        if !is_dir && !is_supported_file(&path) {
            continue;
        }

        let display = if is_dir {
            format!("{name}/")
        } else {
            name.to_owned()
        };
        let full_path = if display_prefix.is_empty() {
            display.clone()
        } else {
            format!("{display_prefix}{display}")
        };
        suggestions.push(PathSuggestion {
            display,
            full_path,
            is_dir,
        });
    }

    suggestions.sort_by(|a, b| {
        b.is_dir.cmp(&a.is_dir).then_with(|| {
            a.display
                .to_ascii_lowercase()
                .cmp(&b.display.to_ascii_lowercase())
        })
    });
    suggestions.truncate(MAX_SUGGESTIONS);
    suggestions
}

/// Computes the longest common prefix shared by all `suggestions`.
#[must_use]
pub fn common_prefix(suggestions: &[PathSuggestion]) -> Option<String> {
    let first = suggestions.first()?;
    let mut prefix_len = first.full_path.len();

    for item in &suggestions[1..] {
        let mut matched = 0usize;
        for (a, b) in first.full_path.chars().zip(item.full_path.chars()) {
            if a == b {
                matched += a.len_utf8();
            } else {
                break;
            }
        }
        prefix_len = prefix_len.min(matched);
    }

    Some(first.full_path[..prefix_len].to_owned())
}

/// Applies bash-style `Tab` completion for `raw_input` against `suggestions`.
///
/// - Single match: accepts it immediately.
/// - Multiple matches sharing a longer common prefix than `raw_input`: extends
///   to that common prefix.
/// - Otherwise: accepts `suggestions[selected_idx]`.
#[must_use]
pub fn apply_bash_tab(
    raw_input: &str,
    suggestions: &[PathSuggestion],
    selected_idx: usize,
) -> Option<String> {
    if suggestions.is_empty() {
        return None;
    }
    if suggestions.len() == 1 {
        return Some(suggestions[0].full_path.clone());
    }
    if let Some(shared) = common_prefix(suggestions)
        && shared.len() > raw_input.len()
    {
        return Some(shared);
    }
    let idx = selected_idx.min(suggestions.len() - 1);
    Some(suggestions[idx].full_path.clone())
}

/// Lists navigable subdirectories and VEDA-compatible files (`.tc`, `.csv`, `.json`) in `dir`.
#[must_use]
pub fn list_launcher_entries(dir: &Path) -> Vec<LauncherEntry> {
    let mut dirs = Vec::new();
    let mut files = Vec::new();

    if let Some(parent) = dir.parent() {
        dirs.push(LauncherEntry {
            label: "../".to_owned(),
            path: parent.to_path_buf(),
            is_dir: true,
            size_bytes: 0,
        });
    }

    if let Ok(read_dir) = fs::read_dir(dir) {
        for entry in read_dir.flatten() {
            if dirs.len() + files.len() >= MAX_DIR_ENTRIES {
                break;
            }
            let path = entry.path();
            let Some(name) = path.file_name().and_then(|n| n.to_str()) else {
                continue;
            };
            if name.starts_with('.') {
                continue;
            }
            let Ok(meta) = entry.metadata() else {
                continue;
            };
            if meta.is_dir() {
                dirs.push(LauncherEntry {
                    label: format!("{name}/"),
                    path,
                    is_dir: true,
                    size_bytes: 0,
                });
            } else if meta.is_file() && is_supported_file(&path) {
                files.push(LauncherEntry {
                    label: name.to_owned(),
                    path,
                    is_dir: false,
                    size_bytes: meta.len(),
                });
            }
        }
    }

    if dirs.len() > 1 {
        let start = usize::from(dirs[0].label == "../");
        dirs[start..].sort_by(|a, b| a.label.cmp(&b.label));
    }
    files.sort_by(|a, b| a.label.cmp(&b.label));
    dirs.extend(files);
    dirs
}

fn split_dir_and_prefix(
    expanded: &str,
    original: &str,
    uses_tilde: bool,
    base_dir: &Path,
) -> (PathBuf, String, String) {
    if expanded.ends_with('/') {
        let dir = resolve_against_base(Path::new(expanded), base_dir);
        let prefix = if uses_tilde {
            original.to_owned()
        } else {
            expanded.to_owned()
        };
        return (dir, prefix, String::new());
    }

    if let Some(slash_pos) = expanded.rfind('/') {
        let dir_part = &expanded[..=slash_pos];
        let name_part = &expanded[slash_pos + 1..];
        let dir = resolve_against_base(Path::new(dir_part), base_dir);
        let display_prefix = if uses_tilde {
            original
                .rfind('/')
                .map_or_else(|| "~/".to_owned(), |pos| original[..=pos].to_owned())
        } else {
            dir_part.to_owned()
        };
        return (dir, display_prefix, name_part.to_owned());
    }

    (base_dir.to_path_buf(), String::new(), expanded.to_owned())
}

fn resolve_against_base(path: &Path, base_dir: &Path) -> PathBuf {
    if path.is_absolute() {
        path.to_path_buf()
    } else {
        base_dir.join(path)
    }
}

fn is_supported_file(path: &Path) -> bool {
    path.extension()
        .and_then(|e| e.to_str())
        .is_some_and(|ext| {
            ext.eq_ignore_ascii_case("tc")
                || ext.eq_ignore_ascii_case("csv")
                || ext.eq_ignore_ascii_case("json")
        })
}
