use sha2::{Digest, Sha256};
use std::fs;
use std::path::{Path, PathBuf};
use std::time::Instant;

pub fn put(folder: &Path, name: &str, bytes: &[u8]) -> Result<String, String> {
    let file = file(folder, name)?;

    let started = Instant::now();
    let hash = Sha256::digest(bytes);
    let hashed = started.elapsed();

    fs::create_dir_all(folder).map_err(|error| format!("{}: {error}", folder.display()))?;
    let unfinished = file.with_extension("unfinished");
    fs::write(&unfinished, bytes).map_err(|error| format!("{}: {error}", unfinished.display()))?;
    fs::rename(&unfinished, &file).map_err(|error| format!("{}: {error}", file.display()))?;
    let written = started.elapsed() - hashed;

    Ok(format!(
        "server hashed {} bytes in {:.1} ms (sha256 {:.8}) and wrote them in {:.1} ms",
        bytes.len(),
        hashed.as_secs_f64() * 1000.0,
        format!("{hash:x}"),
        written.as_secs_f64() * 1000.0
    ))
}

pub fn get(folder: &Path, name: &str) -> Result<Vec<u8>, String> {
    let file = file(folder, name)?;
    fs::read(&file).map_err(|error| format!("{}: {error}", file.display()))
}

fn file(folder: &Path, name: &str) -> Result<PathBuf, String> {
    if name.is_empty()
        || !name
            .chars()
            .all(|character| character.is_ascii_alphanumeric())
    {
        return Err(format!("{name:?} is not a name of letters and digits"));
    }
    Ok(folder.join(format!("{name}.rbxm")))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::env;

    fn folder(test: &str) -> PathBuf {
        env::temp_dir().join(format!(
            "tether-harness-store-{test}-{}",
            std::process::id()
        ))
    }

    #[test]
    fn stored_bytes_are_read_back_unchanged() {
        let folder = folder("round-trip");

        let said = put(&folder, "edit", &[0, 255, 7]).unwrap();
        let read = get(&folder, "edit");
        fs::remove_dir_all(&folder).unwrap();

        assert!(said.starts_with("server hashed 3 bytes in "), "{said}");
        assert_eq!(read.unwrap(), [0, 255, 7]);
    }

    #[test]
    fn a_name_that_could_leave_the_folder_is_refused() {
        let folder = folder("refused");

        assert!(put(&folder, "../edit", b"x").is_err());
        assert!(get(&folder, "").is_err());
        assert!(!folder.exists());
    }
}
