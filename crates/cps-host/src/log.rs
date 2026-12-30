//! Diagnostic log file: overwritten at launch, flushed on every line, and
//! mirrored to stderr.

use std::fs::File;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::time::Instant;

pub struct Log {
    file: Option<File>,
    path: PathBuf,
    start: Instant,
}

impl Log {
    /// Create or truncate the log at `path`. Falls back to stderr if the file
    /// cannot be created.
    pub fn create(path: &Path) -> Log {
        if let Some(parent) = path.parent() {
            let _ = std::fs::create_dir_all(parent);
        }
        let file = File::create(path)
            .map_err(|e| eprintln!("log: cannot write {}: {e}", path.display()))
            .ok();
        Log {
            file,
            path: path.to_owned(),
            start: Instant::now(),
        }
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    /// Write and flush one line of `kind`.
    pub fn line(&mut self, kind: &str, text: &str) {
        let line = format!("[{:8.3}] {kind}: {text}", self.start.elapsed().as_secs_f64());
        eprintln!("{line}");
        if let Some(file) = &mut self.file {
            let _ = writeln!(file, "{line}").and_then(|_| file.flush());
        }
    }
}
