#[cfg(test)]
mod pack;

use std::fs;
use std::io::ErrorKind;
use std::path::{Path, PathBuf};

pub const FILE_NAME: &str = "TetherManagedPlugin.rbxm";

const PACKED_PLUGIN: &[u8] = include_bytes!(concat!(env!("OUT_DIR"), "/Tether.rbxm"));

pub fn install(plugins_folder: &Path) -> Result<PathBuf, String> {
    let file = plugins_folder.join(FILE_NAME);
    written(&file)?;
    Ok(file)
}

/// Writes the packed plugin to a file, making the folders it needs.
pub fn written(file: &Path) -> Result<(), String> {
    if let Some(folder) = file.parent() {
        fs::create_dir_all(folder).map_err(|error| format!("{}: {error}", folder.display()))?;
    }
    fs::write(file, PACKED_PLUGIN).map_err(|error| format!("{}: {error}", file.display()))
}

pub fn uninstall(plugins_folder: &Path) -> Result<Option<PathBuf>, String> {
    let file = plugins_folder.join(FILE_NAME);
    match fs::remove_file(&file) {
        Ok(()) => Ok(Some(file)),
        Err(error) if error.kind() == ErrorKind::NotFound => Ok(None),
        Err(error) => Err(format!("{}: {error}", file.display())),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const PLUGIN_SOURCES: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/../plugin");

    #[test]
    fn the_embedded_plugin_is_the_plugin_folder_packed() {
        let packed = pack::packed(Path::new(PLUGIN_SOURCES)).unwrap();

        assert!(PACKED_PLUGIN == packed.as_slice());
    }

    #[test]
    fn the_embedded_plugin_is_one_instance_named_tether() {
        let dom = rbx_binary::from_reader(PACKED_PLUGIN).unwrap();

        let roots: Vec<&str> = dom
            .root()
            .children()
            .iter()
            .map(|&child| dom.get_by_ref(child).unwrap().name.as_str())
            .collect();
        assert_eq!(roots, ["Tether"]);
    }

    #[test]
    fn install_writes_the_embedded_plugin_creating_the_folder() {
        let home = tempfile::tempdir().unwrap();
        let plugins_folder = home.path().join("Roblox").join("Plugins");

        let file = install(&plugins_folder).unwrap();

        assert_eq!(file, plugins_folder.join(FILE_NAME));
        assert!(fs::read(&file).unwrap() == PACKED_PLUGIN);
    }

    #[test]
    fn install_replaces_an_older_plugin() {
        let plugins_folder = tempfile::tempdir().unwrap();
        fs::write(plugins_folder.path().join(FILE_NAME), b"old").unwrap();

        let file = install(plugins_folder.path()).unwrap();

        assert!(fs::read(&file).unwrap() == PACKED_PLUGIN);
    }

    #[test]
    fn uninstall_removes_the_installed_plugin() {
        let plugins_folder = tempfile::tempdir().unwrap();
        let installed = install(plugins_folder.path()).unwrap();

        let removed = uninstall(plugins_folder.path()).unwrap();

        assert_eq!(removed, Some(installed.clone()));
        assert!(!installed.exists());
    }

    #[test]
    fn uninstall_without_an_installed_plugin_removes_nothing() {
        let plugins_folder = tempfile::tempdir().unwrap();

        assert_eq!(uninstall(plugins_folder.path()).unwrap(), None);
    }
}
