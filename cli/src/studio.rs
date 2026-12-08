use crate::files::names;
use std::env;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::SystemTime;

const HOME: &str = "HOME";
const LOCAL_APP_DATA: &str = "LOCALAPPDATA";
const XDG_CACHE_HOME: &str = "XDG_CACHE_HOME";

const TETHER: &str = "tether";

const PLUGINS_UNDER_HOME_ON_MAC: [&str; 3] = ["Documents", "Roblox", "Plugins"];
const PLUGINS_UNDER_LOCAL_APP_DATA: [&str; 2] = ["Roblox", "Plugins"];

const CACHES_UNDER_HOME_ON_MAC: [&str; 2] = ["Library", "Caches"];
const CACHE_UNDER_LOCAL_APP_DATA: [&str; 2] = [TETHER, "cache"];
const CACHES_UNDER_HOME_ELSEWHERE: &str = ".cache";

const PLACE_EXTENSION: &str = "rbxl";
const LOCK_EXTENSION: &str = "lock";

const STUDIO_ON_MAC: &str = "/Applications/RobloxStudio.app/Contents/MacOS/RobloxStudio";
const VERSIONS_UNDER_LOCAL_APP_DATA: [&str; 2] = ["Roblox", "Versions"];
const STUDIO_IN_A_VERSION: &str = "RobloxStudioBeta.exe";
const EDIT_A_PLACE_FILE: [&str; 3] = ["--task", "EditFile", "--localPlaceFile"];

const PROCESS_STATUS: &str = "ps";
const PROCESS_STATUS_FOR_ONE: &str = "-p";
const TASK_LIST: &str = "tasklist";
const TASK_LIST_AS_BARE_CSV: [&str; 4] = ["/NH", "/FO", "CSV", "/FI"];
const TASK_LIST_PID_FILTER: &str = "PID eq";

const STUDIO_DOES_NOT_RUN_HERE: &str = "Roblox Studio does not run on this system";

#[derive(Clone, Copy)]
enum System {
    Mac,
    Windows,
    Other,
}

struct Environment {
    system: System,
    home: Option<PathBuf>,
    local_app_data: Option<PathBuf>,
    xdg_cache_home: Option<PathBuf>,
}

impl Environment {
    fn current() -> Environment {
        let system = if cfg!(target_os = "macos") {
            System::Mac
        } else if cfg!(windows) {
            System::Windows
        } else {
            System::Other
        };
        Environment {
            system,
            home: variable(HOME),
            local_app_data: variable(LOCAL_APP_DATA),
            xdg_cache_home: variable(XDG_CACHE_HOME),
        }
    }

    fn home(&self) -> Result<&Path, String> {
        self.home.as_deref().ok_or(format!("{HOME} is not set"))
    }

    fn local_app_data(&self) -> Result<&Path, String> {
        self.local_app_data
            .as_deref()
            .ok_or(format!("{LOCAL_APP_DATA} is not set"))
    }
}

struct Version {
    studio: PathBuf,
    installed: SystemTime,
}

pub fn plugins_folder() -> Result<PathBuf, String> {
    plugins_folder_in(&Environment::current())
}

pub fn cached_place(project_key: u64, project_name: &str) -> Result<PathBuf, String> {
    cached_place_in(&Environment::current(), project_key, project_name)
}

pub fn holds_open(place: &Path) -> bool {
    let Ok(lock) = fs::read(lock_beside(place)) else {
        return false;
    };
    pid_in(&String::from_utf8_lossy(&lock)).is_some_and(is_running)
}

pub fn open(place: &Path) -> Result<(), String> {
    let studio = studio_in(&Environment::current())?;
    Command::new(&studio)
        .args(EDIT_A_PLACE_FILE)
        .arg(place)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .map(drop)
        .map_err(|error| format!("{}: {error}", studio.display()))
}

fn variable(name: &str) -> Option<PathBuf> {
    env::var_os(name)
        .filter(|value| !value.is_empty())
        .map(PathBuf::from)
}

fn joined(base: &Path, parts: &[&str]) -> PathBuf {
    parts
        .iter()
        .fold(base.to_path_buf(), |path, part| path.join(part))
}

fn plugins_folder_in(environment: &Environment) -> Result<PathBuf, String> {
    match environment.system {
        System::Mac => Ok(joined(environment.home()?, &PLUGINS_UNDER_HOME_ON_MAC)),
        System::Windows => Ok(joined(
            environment.local_app_data()?,
            &PLUGINS_UNDER_LOCAL_APP_DATA,
        )),
        System::Other => Err(STUDIO_DOES_NOT_RUN_HERE.to_string()),
    }
}

fn cached_place_in(
    environment: &Environment,
    project_key: u64,
    project_name: &str,
) -> Result<PathBuf, String> {
    let file = format!("{}.{PLACE_EXTENSION}", names::stem(project_name));
    Ok(cache_folder_in(environment)?
        .join(format!("{project_key:016x}"))
        .join(file))
}

fn cache_folder_in(environment: &Environment) -> Result<PathBuf, String> {
    match environment.system {
        System::Mac => Ok(joined(environment.home()?, &CACHES_UNDER_HOME_ON_MAC).join(TETHER)),
        System::Windows => Ok(joined(
            environment.local_app_data()?,
            &CACHE_UNDER_LOCAL_APP_DATA,
        )),
        System::Other => {
            let caches = match &environment.xdg_cache_home {
                Some(caches) => caches.clone(),
                None => environment.home()?.join(CACHES_UNDER_HOME_ELSEWHERE),
            };
            Ok(caches.join(TETHER))
        }
    }
}

fn lock_beside(place: &Path) -> PathBuf {
    let mut name = place.file_name().unwrap_or_default().to_os_string();
    name.push(".");
    name.push(LOCK_EXTENSION);
    place.with_file_name(name)
}

fn pid_in(lock: &str) -> Option<u32> {
    lock.split(|character: char| !character.is_ascii_digit())
        .find(|digits| !digits.is_empty())?
        .parse()
        .ok()
        .filter(|&pid| pid != 0)
}

fn is_running(pid: u32) -> bool {
    if cfg!(windows) {
        let listed = format!("\"{pid}\"");
        Command::new(TASK_LIST)
            .args(TASK_LIST_AS_BARE_CSV)
            .arg(format!("{TASK_LIST_PID_FILTER} {pid}"))
            .stdin(Stdio::null())
            .stderr(Stdio::null())
            .output()
            .is_ok_and(|output| String::from_utf8_lossy(&output.stdout).contains(&listed))
    } else {
        Command::new(PROCESS_STATUS)
            .arg(PROCESS_STATUS_FOR_ONE)
            .arg(pid.to_string())
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status()
            .is_ok_and(|status| status.success())
    }
}

fn studio_in(environment: &Environment) -> Result<PathBuf, String> {
    match environment.system {
        System::Mac => {
            let studio = PathBuf::from(STUDIO_ON_MAC);
            if studio.is_file() {
                Ok(studio)
            } else {
                Err(format!("Roblox Studio is not at {STUDIO_ON_MAC}"))
            }
        }
        System::Windows => {
            let versions = joined(
                environment.local_app_data()?,
                &VERSIONS_UNDER_LOCAL_APP_DATA,
            );
            newest_studio_in(&versions).ok_or(format!(
                "Roblox Studio is in no folder under {}",
                versions.display()
            ))
        }
        System::Other => Err(STUDIO_DOES_NOT_RUN_HERE.to_string()),
    }
}

fn newest_studio_in(versions: &Path) -> Option<PathBuf> {
    fs::read_dir(versions)
        .ok()?
        .filter_map(Result::ok)
        .filter_map(|entry| {
            let studio = entry.path().join(STUDIO_IN_A_VERSION);
            let installed = entry.metadata().ok()?.modified().ok()?;
            studio.is_file().then_some(Version { studio, installed })
        })
        .max_by_key(|version| version.installed)
        .map(|version| version.studio)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;

    fn environment(system: System) -> Environment {
        Environment {
            system,
            home: Some(PathBuf::from("/home/someone")),
            local_app_data: Some(PathBuf::from("/local")),
            xdg_cache_home: None,
        }
    }

    fn installed(versions: &Path, version: &str, with_studio: bool, age_in_days: u64) -> PathBuf {
        let folder = versions.join(version);
        fs::create_dir_all(&folder).unwrap();
        let studio = folder.join(STUDIO_IN_A_VERSION);
        if with_studio {
            fs::write(&studio, b"").unwrap();
        }
        let installed = SystemTime::now() - Duration::from_secs(age_in_days * 24 * 60 * 60);
        opened_for_its_times(&folder)
            .set_modified(installed)
            .unwrap();
        studio
    }

    /// Opens a folder so that its times can be set: Windows opens a folder only with backup
    /// semantics, and sets times only with the right to write attributes.
    fn opened_for_its_times(folder: &Path) -> fs::File {
        #[cfg(windows)]
        {
            use std::os::windows::fs::OpenOptionsExt;
            const FILE_WRITE_ATTRIBUTES: u32 = 0x0100;
            const FILE_FLAG_BACKUP_SEMANTICS: u32 = 0x0200_0000;
            fs::OpenOptions::new()
                .access_mode(FILE_WRITE_ATTRIBUTES)
                .custom_flags(FILE_FLAG_BACKUP_SEMANTICS)
                .open(folder)
                .unwrap()
        }
        #[cfg(not(windows))]
        {
            fs::File::open(folder).unwrap()
        }
    }

    struct LockedPlace {
        _folder: tempfile::TempDir,
        place: PathBuf,
    }

    fn place_with_lock(lock: &str) -> LockedPlace {
        let folder = tempfile::tempdir().unwrap();
        let place = folder.path().join("build.rbxl");
        fs::write(&place, b"").unwrap();
        fs::write(folder.path().join("build.rbxl.lock"), lock).unwrap();
        LockedPlace {
            _folder: folder,
            place,
        }
    }

    #[test]
    fn plugins_on_a_mac_live_under_documents_in_home() {
        assert_eq!(
            plugins_folder_in(&environment(System::Mac)).unwrap(),
            Path::new("/home/someone/Documents/Roblox/Plugins")
        );
    }

    #[test]
    fn plugins_on_windows_live_under_local_app_data() {
        assert_eq!(
            plugins_folder_in(&environment(System::Windows)).unwrap(),
            Path::new("/local").join("Roblox").join("Plugins")
        );
    }

    #[test]
    fn a_system_without_studio_has_no_plugins_folder() {
        assert!(plugins_folder_in(&environment(System::Other)).is_err());
    }

    #[test]
    fn a_mac_without_home_has_no_plugins_folder() {
        let mut environment = environment(System::Mac);
        environment.home = None;
        assert!(plugins_folder_in(&environment).unwrap_err().contains(HOME));
    }

    #[test]
    fn the_cached_place_on_a_mac_is_under_library_caches_by_its_key() {
        assert_eq!(
            cached_place_in(&environment(System::Mac), 0xab, "Game").unwrap(),
            Path::new("/home/someone/Library/Caches/tether/00000000000000ab/Game.rbxl")
        );
    }

    #[test]
    fn the_cached_place_on_windows_is_under_local_app_data() {
        assert_eq!(
            cached_place_in(&environment(System::Windows), u64::MAX, "Game").unwrap(),
            Path::new("/local")
                .join("tether")
                .join("cache")
                .join("ffffffffffffffff")
                .join("Game.rbxl")
        );
    }

    #[test]
    fn the_cached_place_elsewhere_prefers_the_xdg_cache_home() {
        let mut environment = environment(System::Other);
        environment.xdg_cache_home = Some(PathBuf::from("/xdg"));
        assert_eq!(
            cached_place_in(&environment, 1, "Game").unwrap(),
            Path::new("/xdg/tether/0000000000000001/Game.rbxl")
        );
    }

    #[test]
    fn the_cached_place_elsewhere_falls_back_to_the_cache_in_home() {
        assert_eq!(
            cached_place_in(&environment(System::Other), 1, "Game").unwrap(),
            Path::new("/home/someone/.cache/tether/0000000000000001/Game.rbxl")
        );
    }

    #[test]
    fn the_cached_place_is_named_by_the_safe_stem_of_the_project() {
        let place = cached_place_in(&environment(System::Mac), 1, "Tower/Defense v2.1").unwrap();
        assert_eq!(place.file_name().unwrap(), "Tower_Defense v2.1.rbxl");
    }

    #[test]
    fn the_lock_sits_beside_the_place_named_after_its_whole_file_name() {
        assert_eq!(
            lock_beside(Path::new("/places/build.rbxl")),
            Path::new("/places/build.rbxl.lock")
        );
    }

    #[test]
    fn the_pid_is_the_first_number_in_the_lock() {
        assert_eq!(pid_in("4321\n"), Some(4321));
        assert_eq!(pid_in("pid: 4321"), Some(4321));
        assert_eq!(pid_in("no number"), None);
        assert_eq!(pid_in("0"), None);
    }

    #[test]
    fn a_place_without_a_lock_is_not_held_open() {
        let folder = tempfile::tempdir().unwrap();
        assert!(!holds_open(&folder.path().join("build.rbxl")));
    }

    #[test]
    fn a_lock_naming_a_live_process_holds_the_place() {
        let locked = place_with_lock(&std::process::id().to_string());
        assert!(holds_open(&locked.place));
    }

    #[test]
    fn a_lock_naming_a_dead_process_does_not_hold_the_place() {
        let locked = place_with_lock("999999999");
        assert!(!holds_open(&locked.place));
    }

    #[test]
    fn a_lock_without_a_pid_does_not_hold_the_place() {
        let locked = place_with_lock("");
        assert!(!holds_open(&locked.place));
    }

    #[test]
    fn studio_on_windows_is_the_newest_version_that_holds_it() {
        let versions = tempfile::tempdir().unwrap();
        installed(versions.path(), "version-old", true, 30);
        let newest = installed(versions.path(), "version-new", true, 1);
        installed(versions.path(), "version-player", false, 0);
        assert_eq!(newest_studio_in(versions.path()), Some(newest));
    }

    #[test]
    fn missing_studio_on_windows_names_where_it_was_looked_for() {
        let local_app_data = tempfile::tempdir().unwrap();
        let mut environment = environment(System::Windows);
        environment.local_app_data = Some(local_app_data.path().to_path_buf());
        let versions = local_app_data.path().join("Roblox").join("Versions");
        assert!(
            studio_in(&environment)
                .unwrap_err()
                .contains(&versions.display().to_string())
        );
    }
}
