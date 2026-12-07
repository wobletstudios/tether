//! Watches the project's files and reports what changed in batches.

use notify::{RecommendedWatcher, RecursiveMode, Watcher};
use std::path::{Path, PathBuf};
use std::sync::mpsc::{self, RecvTimeoutError};
use std::thread;
use std::time::{Duration, Instant};

const QUIET_FOR: Duration = Duration::from_millis(30);
const LONGEST_BATCH: Duration = Duration::from_millis(250);

pub struct Watch {
    _watcher: RecommendedWatcher,
}

/// Watches the roots and reports the paths that changed in batches, each sent once changes
/// have been quiet for a moment. When the system says events were lost, every watched folder
/// is reported, so that it is read again whole.
pub fn start(
    roots: &[PathBuf],
    mut report: impl FnMut(Vec<PathBuf>) + Send + 'static,
) -> Result<Watch, String> {
    let (seen, events) = mpsc::channel::<PathBuf>();
    let folders: Vec<PathBuf> = roots.iter().filter(|root| root.is_dir()).cloned().collect();
    let mut watcher = notify::recommended_watcher(move |event: notify::Result<notify::Event>| {
        for path in changed(event, &folders) {
            let _ = seen.send(path);
        }
    })
    .map_err(|error| error.to_string())?;
    for root in roots {
        let mode = if root.is_dir() {
            RecursiveMode::Recursive
        } else {
            RecursiveMode::NonRecursive
        };
        watcher
            .watch(root, mode)
            .map_err(|error| format!("{}: {error}", root.display()))?;
    }

    thread::spawn(move || {
        while let Ok(first) = events.recv() {
            let started = Instant::now();
            let mut batch = vec![first];
            while started.elapsed() < LONGEST_BATCH {
                match events.recv_timeout(QUIET_FOR) {
                    Ok(path) => batch.push(path),
                    Err(RecvTimeoutError::Timeout) => break,
                    Err(RecvTimeoutError::Disconnected) => return,
                }
            }
            batch.sort();
            batch.dedup();
            report(batch);
        }
    });
    Ok(Watch { _watcher: watcher })
}

/// Gives the paths one event from the system names, or every watched folder when the event
/// says events were lost or the watch failed.
fn changed(event: notify::Result<notify::Event>, folders: &[PathBuf]) -> Vec<PathBuf> {
    match event {
        Ok(event) if event.need_rescan() => folders.to_vec(),
        Ok(event) if event.kind.is_access() => Vec::new(),
        Ok(event) => event.paths,
        Err(_) => folders.to_vec(),
    }
}

pub fn covering(paths: impl Iterator<Item = PathBuf>) -> Vec<PathBuf> {
    let mut sorted: Vec<PathBuf> = paths.collect();
    sorted.sort();
    sorted.dedup();
    let mut covering: Vec<PathBuf> = Vec::new();
    for path in sorted {
        if !covering.iter().any(|kept| is_under(&path, kept)) {
            covering.push(path);
        }
    }
    covering
}

fn is_under(path: &Path, ancestor: &Path) -> bool {
    path.starts_with(ancestor)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    #[test]
    fn changes_made_together_arrive_as_one_batch() {
        let folder = tempfile::tempdir().unwrap();
        let root = folder.path().canonicalize().unwrap();
        let (report, batches) = mpsc::channel();
        let _watch = start(std::slice::from_ref(&root), move |batch| {
            let _ = report.send(batch);
        })
        .unwrap();
        thread::sleep(Duration::from_millis(200));

        fs::write(root.join("a.luau"), "a").unwrap();
        fs::write(root.join("b.luau"), "b").unwrap();

        let mut seen: Vec<PathBuf> = Vec::new();
        let deadline = Instant::now() + Duration::from_secs(10);
        while Instant::now() < deadline
            && !(seen.contains(&root.join("a.luau")) && seen.contains(&root.join("b.luau")))
        {
            if let Ok(batch) = batches.recv_timeout(Duration::from_millis(100)) {
                seen.extend(batch);
            }
        }
        assert!(seen.contains(&root.join("a.luau")), "{seen:?}");
        assert!(seen.contains(&root.join("b.luau")), "{seen:?}");
    }

    #[test]
    fn lost_events_report_every_watched_folder() {
        let folders = [PathBuf::from("/p/src"), PathBuf::from("/p/assets")];
        let lost =
            notify::Event::new(notify::EventKind::Other).set_flag(notify::event::Flag::Rescan);

        assert_eq!(changed(Ok(lost), &folders), folders);
        assert_eq!(
            changed(Err(notify::Error::generic("watch failed")), &folders),
            folders
        );
    }

    #[test]
    fn an_event_reports_its_own_paths() {
        let folders = [PathBuf::from("/p/src")];
        let edited = notify::Event::new(notify::EventKind::Modify(notify::event::ModifyKind::Any))
            .add_path(PathBuf::from("/p/src/a.luau"));

        assert_eq!(
            changed(Ok(edited), &folders),
            [PathBuf::from("/p/src/a.luau")]
        );
    }

    #[test]
    fn a_path_inside_another_is_covered_by_it() {
        let covering = covering(
            ["/p/src/ui", "/p/src", "/p/other", "/p/src/ui/x", "/p/srcs"]
                .into_iter()
                .map(PathBuf::from),
        );

        assert_eq!(
            covering,
            [
                PathBuf::from("/p/other"),
                PathBuf::from("/p/src"),
                PathBuf::from("/p/srcs")
            ]
        );
    }
}
