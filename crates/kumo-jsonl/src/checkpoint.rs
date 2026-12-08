use camino::{Utf8Path, Utf8PathBuf};
use serde::{Deserialize, Serialize};
use std::io::Write;
use std::time::{Duration, SystemTime};

/// Prefix reserved for checkpoint files whose atomic writes are still in
/// progress.
pub const CHECKPOINT_TEMP_PREFIX: &str = ".tmp.checkpoint.";

/// Returns whether `name` would produce a checkpoint file that collides with
/// the reserved temporary-write namespace. Such a name cannot be used because a
/// directory scan would treat its checkpoint as an in-progress write and ignore
/// it.
pub fn is_reserved_checkpoint_name(name: &str) -> bool {
    // The 1.. here is because the constant starts with `.` but the
    // `name` parameter here doesn't have a `.` prefix
    name.starts_with(&CHECKPOINT_TEMP_PREFIX[1..])
}

/// Age past which a leftover checkpoint temp file is treated as abandoned. A
/// committed write renames its temp file into place within microseconds of
/// creating it. A temp file older than this was never renamed, which means the
/// process that created it exited before finishing the write.
pub const CHECKPOINT_TEMP_MAX_AGE: Duration = Duration::from_secs(300);

/// Reject a filesystem path containing a `..` component or a NUL byte.
/// Matches `config::sanitize_untrusted_path` and `dir_probe::reject_parent_dir`.
pub(crate) fn reject_parent_dir(path: &std::path::Path) -> anyhow::Result<&std::path::Path> {
    if path.as_os_str().to_string_lossy().contains('\0') {
        anyhow::bail!("refusing filesystem path containing NUL");
    }
    if path
        .components()
        .any(|component| matches!(component, std::path::Component::ParentDir))
    {
        anyhow::bail!(
            "refusing filesystem path '{}': it contains a '..' component",
            path.display()
        );
    }
    Ok(path)
}

/// Reject a single filename or suffix component that could escape its parent directory.
pub(crate) fn validate_single_component_name(label: &str, name: &str) -> anyhow::Result<()> {
    if name.contains('\0') || name.contains('/') || name.contains('\\') {
        anyhow::bail!("{label} {name:?} must not contain path separators or NUL");
    }
    if name == "." || name == ".." {
        anyhow::bail!("{label} {name:?} must not be '.' or '..'");
    }
    Ok(())
}

/// Reject a glob pattern that is rooted/prefixed, contains `..` or NUL, or
/// uses `\`. `filenamegen` treats `\` as an escape, so `.\./x/*` and `\../x/*`
/// are parent-directory globs while Rust path components still look relative.
pub(crate) fn validate_relative_pattern(pattern: &str) -> anyhow::Result<()> {
    if pattern.contains('\\') {
        anyhow::bail!("refusing glob pattern '{pattern}': it contains a backslash");
    }
    let path = reject_parent_dir(std::path::Path::new(pattern))?;
    if path.components().any(|component| {
        matches!(
            component,
            std::path::Component::RootDir | std::path::Component::Prefix(_)
        )
    }) {
        anyhow::bail!("refusing absolute glob pattern '{pattern}': must be relative to directory");
    }
    Ok(())
}

/// Remove checkpoint temp files in `directory` left behind by a process that
/// crashed between writing and renaming a checkpoint. Only entries older than
/// `max_age` are removed, leaving a temp file currently being written by
/// another consumer process untouched. Best-effort: a missing directory or a
/// per-entry failure is skipped rather than reported.
pub fn sweep_orphaned_temp_files(directory: &Utf8Path, max_age: Duration) {
    let Ok(dir) = reject_parent_dir(directory.as_std_path()) else {
        return;
    };
    let Ok(read_dir) = std::fs::read_dir(dir) else {
        return;
    };
    let now = SystemTime::now();
    for entry in read_dir.flatten() {
        let name = entry.file_name();
        let Some(name) = name.to_str() else {
            continue;
        };
        if !name.starts_with(CHECKPOINT_TEMP_PREFIX) {
            continue;
        }
        let is_old = entry
            .metadata()
            .and_then(|m| m.modified())
            .ok()
            .and_then(|modified| now.duration_since(modified).ok())
            .is_some_and(|age| age >= max_age);
        if is_old {
            match std::fs::remove_file(entry.path()) {
                Ok(()) => {}
                // We treat not found as success because the goal of the sweep
                // is an absent file.
                Err(err) if err.kind() == std::io::ErrorKind::NotFound => {}
                Err(err) => tracing::warn!(
                    "removing orphaned checkpoint temp file {:?}: {err:#}",
                    entry.path()
                ),
            }
        }
    }
}

/// Persisted checkpoint data recording the current file and line position.
#[derive(Deserialize, Serialize, Debug, Clone, PartialEq)]
pub struct CheckpointData {
    pub file: String,
    pub line: usize,
}

impl CheckpointData {
    /// Load a checkpoint from the given path.
    /// Returns `Ok(None)` if the file does not exist.
    pub async fn load(path: &Utf8PathBuf) -> anyhow::Result<Option<Self>> {
        let std_path = reject_parent_dir(path.as_std_path())?;
        match tokio::fs::read(std_path).await {
            Ok(bytes) => {
                let data: Self = serde_json::from_slice(&bytes)?;
                Ok(Some(data))
            }
            Err(err) if err.kind() == std::io::ErrorKind::NotFound => Ok(None),
            Err(err) => Err(err.into()),
        }
    }

    /// Atomically write a checkpoint file by writing to a temporary
    /// file in the same directory and then renaming it into place.
    pub fn save_atomic(
        checkpoint_path: &Utf8PathBuf,
        file: &Utf8PathBuf,
        line: usize,
    ) -> anyhow::Result<()> {
        let std_path = reject_parent_dir(checkpoint_path.as_std_path())?;
        let data = Self {
            file: file.to_string(),
            line,
        };
        let json = serde_json::to_string(&data)?;
        let dir = checkpoint_path
            .parent()
            .unwrap_or_else(|| Utf8Path::new("."));
        let mut tmp = tempfile::Builder::new()
            .prefix(CHECKPOINT_TEMP_PREFIX)
            .tempfile_in(dir.as_std_path())?;
        tmp.write_all(json.as_bytes())?;
        tmp.persist(std_path)?;
        Ok(())
    }
}

#[cfg(test)]
mod path_validation_tests {
    use super::{reject_parent_dir, validate_relative_pattern, validate_single_component_name};
    use std::path::Path;

    #[test]
    fn rejects_parent_dir_and_nul() {
        assert!(reject_parent_dir(Path::new("/var/log/kumomta")).is_ok());
        assert!(reject_parent_dir(Path::new("../etc/passwd")).is_err());
        assert!(reject_parent_dir(Path::new("foo/bar\0baz")).is_err());
    }

    #[test]
    fn rejects_escaping_component_names() {
        assert!(validate_single_component_name("checkpoint_name", "cp-1").is_ok());
        assert!(validate_single_component_name("checkpoint_name", "./../../etc/cron").is_err());
        assert!(validate_single_component_name("checkpoint_name", "..").is_err());
        assert!(validate_single_component_name("suffix", "/escape").is_err());
    }

    #[test]
    fn rejects_absolute_and_parent_patterns() {
        assert!(validate_relative_pattern("*").is_ok());
        assert!(validate_relative_pattern("sub/*.zst").is_ok());
        assert!(validate_relative_pattern("/other/logs/*.zst").is_err());
        assert!(validate_relative_pattern("../other/*.zst").is_err());
        assert!(validate_relative_pattern(r".\./x/*").is_err());
        assert!(validate_relative_pattern(r"\../x/*").is_err());
    }

    #[test]
    fn scan_backlog_rejects_absolute_pattern_before_reading() {
        let err = crate::backlog::scan_backlog(
            camino::Utf8Path::new("/var/log/kumomta"),
            "/other/logs/*.zst",
        )
        .unwrap_err();
        assert!(
            err.to_string().contains("absolute"),
            "expected absolute-pattern rejection, got {err}"
        );
    }
}
