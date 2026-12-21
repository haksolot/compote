//! Watching a project's files for `compote dev --watch`.
//!
//! Files are watched with the `notify` crate, which uses each OS's own API (inotify on
//! Linux, ReadDirectoryChangesW on Windows, FSEvents on macOS), so it needs nothing
//! installed (ADR-4d50) and builds on the three OSes (ADR-594c). Its events go through a
//! channel; a save usually makes several, so they are gathered until the files are quiet.

use std::path::{Component, Path, PathBuf};
use std::time::Duration;

use anyhow::{Context, Result};
use notify::{EventKind, RecursiveMode, Watcher as _, event::ModifyKind};
use tokio::sync::mpsc::{UnboundedReceiver, unbounded_channel};

/// How long the files must stay quiet before a batch of changes is acted on: editors write a
/// file in several steps, and a "save all" touches several files.
pub const QUIET: Duration = Duration::from_millis(300);

/// Changed files under a project, as they are reported.
pub struct Changes {
    // Watching stops when it is dropped.
    _watcher: notify::RecommendedWatcher,
    receiver: UnboundedReceiver<PathBuf>,
}

/// Starts watching every file under `root`, except build output and hidden directories.
pub fn start(root: &Path) -> Result<Changes> {
    let (sender, receiver) = unbounded_channel();
    // The watcher may report paths with symbolic links resolved (FSEvents does, and macOS's
    // temporary directory is one), so both forms of the root are tried.
    let mut bases = vec![root.to_owned()];
    if let Ok(canonical) = root.canonicalize()
        && canonical != root
    {
        bases.push(canonical);
    }
    let mut watcher = notify::recommended_watcher(move |event: notify::Result<notify::Event>| {
        let Ok(event) = event else { return };
        if !is_change(&event.kind) {
            return;
        }
        for path in event.paths {
            if bases.iter().any(|base| relevant(base, &path)) {
                let _ = sender.send(path);
            }
        }
    })
    .context("can't watch the project's files")?;
    watcher
        .watch(root, RecursiveMode::Recursive)
        .with_context(|| format!("can't watch {}", root.display()))?;
    Ok(Changes {
        _watcher: watcher,
        receiver,
    })
}

impl Changes {
    /// Waits for a file to change, then for the files to stay quiet for `QUIET`, and returns
    /// the files changed, each once, in the order they first changed. None if watching stopped.
    pub async fn next_batch(&mut self) -> Option<Vec<PathBuf>> {
        let first = self.receiver.recv().await?;
        let mut batch = vec![first];
        loop {
            match tokio::time::timeout(QUIET, self.receiver.recv()).await {
                Ok(Some(path)) => add(&mut batch, path),
                Ok(None) | Err(_) => return Some(batch),
            }
        }
    }

    /// The files changed since the last call, without waiting.
    pub fn pending(&mut self) -> Vec<PathBuf> {
        let mut batch = Vec::new();
        while let Ok(path) = self.receiver.try_recv() {
            add(&mut batch, path);
        }
        batch
    }
}

fn add(batch: &mut Vec<PathBuf>, path: PathBuf) {
    if !batch.contains(&path) {
        batch.push(path);
    }
}

/// Whether an event is a file's contents or name changing, rather than a read or a change
/// of permissions or times.
fn is_change(kind: &EventKind) -> bool {
    match kind {
        EventKind::Create(_) | EventKind::Remove(_) | EventKind::Any => true,
        EventKind::Modify(ModifyKind::Metadata(_)) => false,
        EventKind::Modify(_) => true,
        EventKind::Access(_) | EventKind::Other => false,
    }
}

/// Whether a change to `path` calls for a rebuild: anything in the project but compote's
/// output (`compote/`), hidden files and directories (`.build`, `.git`, `.swiftpm`...) and
/// editors' backup and swap files.
pub fn relevant(root: &Path, path: &Path) -> bool {
    let Ok(relative) = path.strip_prefix(root) else {
        return false;
    };
    let mut components = relative.components().peekable();
    if components.peek().is_none() {
        return false;
    }
    let mut first = true;
    for component in components {
        let Component::Normal(name) = component else {
            return false;
        };
        let name = name.to_string_lossy();
        if name.starts_with('.') || (first && name == "compote") {
            return false;
        }
        first = false;
    }
    let name = relative
        .file_name()
        .map(|n| n.to_string_lossy())
        .unwrap_or_default();
    !(name.ends_with('~')
        || name.starts_with('#')
        || name.ends_with(".swp")
        || name.ends_with(".swx")
        || name.ends_with(".tmp")
        // vim checks that it can write a directory with this file.
        || name == "4913")
}

/// One line naming what changed, relative to `root`.
pub fn describe(root: &Path, batch: &[PathBuf]) -> String {
    let name = |path: &PathBuf| {
        path.strip_prefix(root)
            .unwrap_or(path)
            .display()
            .to_string()
    };
    // Name a file still there: editors save through temporary files that are gone by now.
    let shown = batch
        .iter()
        .find(|path| path.is_file())
        .or_else(|| batch.first());
    match shown {
        None => "Nothing changed".to_owned(),
        Some(one) if batch.len() == 1 => format!("Changed: {}", name(one)),
        Some(one) => format!("Changed: {} and {} more", name(one), batch.len() - 1),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sources_are_relevant_and_output_is_not() {
        let root = Path::new("/p/Hello");
        let relevant = |path: &str| relevant(root, &root.join(path));
        assert!(relevant("Sources/Hello/ContentView.swift"));
        assert!(relevant("Package.swift"));
        assert!(relevant("compote.yml"));
        assert!(relevant("Resources/Assets.xcassets/Contents.json"));
        // Only the top-level compote/ is build output.
        assert!(relevant("Sources/compote/File.swift"));
        assert!(!relevant("compote/Hello.app/Info.plist"));
        assert!(!relevant("compote/.compote-tmp/pack/Package.swift"));
        assert!(!relevant(".build/debug/Hello"));
        assert!(!relevant(".git/index"));
        assert!(!relevant("Sources/Hello/.ContentView.swift.swp"));
        assert!(!relevant("Sources/Hello/ContentView.swift~"));
        assert!(!relevant("Sources/Hello/4913"));
        assert!(!relevant(""));
        assert!(!self::relevant(root, Path::new("/elsewhere/File.swift")));
    }

    #[test]
    fn describes_a_batch_by_a_file_still_there() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        let kept = root.join("Kept.swift");
        std::fs::write(&kept, "").unwrap();
        assert_eq!(
            describe(root, &[root.join("sedtqX1q4"), kept]),
            "Changed: Kept.swift and 1 more"
        );
    }

    #[test]
    fn describes_a_batch() {
        let root = Path::new("/p");
        let a = root.join("A.swift");
        let b = root.join("B.swift");
        assert_eq!(
            describe(root, std::slice::from_ref(&a)),
            format!("Changed: {}", Path::new("A.swift").display())
        );
        assert_eq!(describe(root, &[a, b]), "Changed: A.swift and 1 more");
    }

    #[test]
    fn reads_and_metadata_are_not_changes() {
        use notify::event::{AccessKind, CreateKind, DataChange, MetadataKind};
        assert!(is_change(&EventKind::Create(CreateKind::File)));
        assert!(is_change(&EventKind::Modify(ModifyKind::Data(
            DataChange::Any
        ))));
        assert!(is_change(&EventKind::Modify(ModifyKind::Any)));
        assert!(!is_change(&EventKind::Modify(ModifyKind::Metadata(
            MetadataKind::WriteTime
        ))));
        assert!(!is_change(&EventKind::Access(AccessKind::Any)));
    }

    /// Saves made in a burst come back as one batch, each file once; saves made while
    /// nobody waits (during a build) are all there afterwards.
    #[tokio::test]
    async fn saves_are_coalesced() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().to_owned();
        std::fs::create_dir_all(root.join("Sources")).unwrap();
        std::fs::create_dir_all(root.join("compote")).unwrap();
        let mut changes = start(&root).unwrap();
        // Some backends start reporting a moment after watch() returns.
        tokio::time::sleep(Duration::from_millis(200)).await;

        let a = root.join("Sources").join("A.swift");
        let b = root.join("Sources").join("B.swift");
        for i in 0..3 {
            std::fs::write(&a, format!("let a = {i}")).unwrap();
            std::fs::write(&b, format!("let b = {i}")).unwrap();
        }
        std::fs::write(root.join("compote").join("out"), "x").unwrap();
        let batch = tokio::time::timeout(Duration::from_secs(10), changes.next_batch())
            .await
            .expect("no change reported")
            .unwrap();
        let mut names: Vec<_> = batch
            .iter()
            .map(|p| p.file_name().unwrap().to_string_lossy().into_owned())
            // Some backends also report the directory the files are in.
            .filter(|name| name.ends_with(".swift"))
            .collect();
        names.sort();
        assert_eq!(names, ["A.swift", "B.swift"]);
        assert!(!batch.iter().any(|p| p.ends_with("out")));
        changes.pending();

        // During a "build": nobody reads, saves pile up.
        std::fs::write(&a, "let a = 9").unwrap();
        tokio::time::sleep(Duration::from_millis(500)).await;
        let pending = changes.pending();
        assert!(
            pending
                .iter()
                .any(|p| p.ends_with(Path::new("Sources").join("A.swift"))),
            "{pending:?}"
        );
    }
}
