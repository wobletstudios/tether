use rbx_dom_weak::{InstanceBuilder, WeakDom};
use std::env;
use std::fs;
use std::io::ErrorKind;
use std::path::{Path, PathBuf};

const SOURCES: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/plugin");

const ENTRY: &str = "init.server.luau";

const NAME: &str = "TetherHarness";

const ACTOR: &str = "actor";

const SCRIPT_ENDING: &str = ".server.luau";

pub fn run(arguments: &[String]) -> Result<(), String> {
    let file = plugins_folder()?.join(format!("{NAME}.rbxm"));
    match arguments {
        [action] if action == "install" => {
            let plugin = pack(Path::new(SOURCES))?;
            if let Some(folder) = file.parent() {
                fs::create_dir_all(folder)
                    .map_err(|error| format!("{}: {error}", folder.display()))?;
            }
            fs::write(&file, plugin).map_err(|error| format!("{}: {error}", file.display()))?;
            println!("installed the plugin at {}", file.display());
            Ok(())
        }
        [action] if action == "uninstall" => match fs::remove_file(&file) {
            Ok(()) => {
                println!("removed the plugin at {}", file.display());
                Ok(())
            }
            Err(error) if error.kind() == ErrorKind::NotFound => {
                println!("the plugin isn't installed at {}", file.display());
                Ok(())
            }
            Err(error) => Err(format!("{}: {error}", file.display())),
        },
        _ => Err("plugin needs install or uninstall".to_string()),
    }
}

pub fn pack(folder: &Path) -> Result<Vec<u8>, String> {
    let script = InstanceBuilder::new("Script")
        .with_name(NAME)
        .with_property("Source", read(&folder.join(ENTRY))?)
        .with_children(modules(folder)?);
    let dom = WeakDom::new(script);

    let mut bytes = Vec::new();
    rbx_binary::to_writer(&mut bytes, &dom, &[dom.root_ref()])
        .map_err(|error| error.to_string())?;
    Ok(bytes)
}

fn modules(folder: &Path) -> Result<Vec<InstanceBuilder>, String> {
    let entries = fs::read_dir(folder).map_err(|error| format!("{}: {error}", folder.display()))?;
    let mut paths: Vec<PathBuf> = entries
        .filter_map(|entry| Some(entry.ok()?.path()))
        .collect();
    paths.sort();

    let mut packed = Vec::new();
    for path in paths {
        let Some(stem) = path.file_stem().and_then(|stem| stem.to_str()) else {
            continue;
        };
        let script = path
            .file_name()
            .and_then(|name| name.to_str())
            .and_then(|name| name.strip_suffix(SCRIPT_ENDING));
        if path.is_dir() {
            let class = match path.extension() {
                Some(extension) if extension == ACTOR => "Actor",
                _ => "Folder",
            };
            packed.push(
                InstanceBuilder::new(class)
                    .with_name(stem)
                    .with_children(modules(&path)?),
            );
        } else if let Some(name) = script.filter(|_| !path.ends_with(ENTRY)) {
            packed.push(
                InstanceBuilder::new("Script")
                    .with_name(name)
                    .with_property("Source", read(&path)?),
            );
        } else if path
            .extension()
            .is_some_and(|extension| extension == "luau")
            && !path.ends_with(ENTRY)
        {
            packed.push(
                InstanceBuilder::new("ModuleScript")
                    .with_name(stem)
                    .with_property("Source", read(&path)?),
            );
        }
    }
    Ok(packed)
}

fn read(file: &Path) -> Result<String, String> {
    fs::read_to_string(file).map_err(|error| format!("{}: {error}", file.display()))
}

#[cfg(target_os = "windows")]
fn plugins_folder() -> Result<PathBuf, String> {
    let local = env::var_os("LOCALAPPDATA")
        .ok_or("couldn't find Studio's plugins folder, since LOCALAPPDATA isn't set")?;
    Ok(PathBuf::from(local).join("Roblox").join("Plugins"))
}

#[cfg(target_os = "macos")]
fn plugins_folder() -> Result<PathBuf, String> {
    let home =
        env::var_os("HOME").ok_or("couldn't find Studio's plugins folder, since HOME isn't set")?;
    Ok(PathBuf::from(home)
        .join("Documents")
        .join("Roblox")
        .join("Plugins"))
}

#[cfg(not(any(target_os = "windows", target_os = "macos")))]
fn plugins_folder() -> Result<PathBuf, String> {
    Err(
        "Roblox Studio only runs on Windows and macOS, so there is nowhere to put its plugin"
            .to_string(),
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use rbx_dom_weak::types::Variant;

    #[test]
    fn the_plugin_packs_as_one_script_holding_its_modules() {
        let bytes = pack(Path::new(SOURCES)).unwrap();

        let dom = rbx_binary::from_reader(bytes.as_slice()).unwrap();
        let script = dom.get_by_ref(dom.root().children()[0]).unwrap();
        assert_eq!(
            (script.class.as_str(), script.name.as_str()),
            ("Script", NAME)
        );
        let Some(Variant::String(source)) = script.properties.get(&"Source".into()) else {
            panic!("the script has no source");
        };
        assert!(source.contains("require(\"@self/Server\")"));

        let children: Vec<(&str, &str)> = script
            .children()
            .iter()
            .map(|&child| dom.get_by_ref(child).unwrap())
            .map(|child| (child.class.as_str(), child.name.as_str()))
            .collect();
        assert_eq!(
            children,
            [
                ("Folder", "Experiments"),
                ("ModuleScript", "Frames"),
                ("ModuleScript", "Grafts"),
                ("ModuleScript", "Measure"),
                ("Actor", "ParallelWorker"),
                ("Actor", "ParallelWorker2"),
                ("Actor", "ParallelWorker3"),
                ("Actor", "ParallelWorker4"),
                ("ModuleScript", "Server")
            ]
        );
        let worker = dom.get_by_ref(script.children()[4]).unwrap();
        let inside = dom.get_by_ref(worker.children()[0]).unwrap();
        assert_eq!(
            (inside.class.as_str(), inside.name.as_str()),
            ("Script", "Worker")
        );

        let experiments = dom.get_by_ref(script.children()[0]).unwrap();
        let packed = experiments
            .children()
            .iter()
            .map(|&child| dom.get_by_ref(child).unwrap())
            .any(|child| child.class == "ModuleScript" && child.name == "Load");
        assert!(packed, "Experiments/Load.luau was not packed");
    }
}
