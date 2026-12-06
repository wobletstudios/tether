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

pub fn start(
    roots: &[PathBuf],
    mut report: impl FnMut(Vec<PathBuf>) + Send + 'static,
) -> Result<Watch, String> {
    let (seen, events) = mpsc::channel::<PathBuf>();
    let mut watcher = notify::recommended_watcher(move |event: notify::Result<notify::Event>| {
        if let Ok(event) = event
            && !event.kind.is_access()
        {
            for path in event.paths {
                let _ = seen.send(path);
            }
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
