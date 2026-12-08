use rbx_dom_weak::{InstanceBuilder, WeakDom};
use std::fs;
use std::path::{Path, PathBuf};

const ROOT_NAME: &str = "Tether";
const TESTS_FOLDER: &str = "Tests";
const HIDDEN_PREFIX: char = '.';
const BYTE_ORDER_MARK: char = '\u{feff}';
const CRLF: &str = "\r\n";
const LF: &str = "\n";

const SCRIPT: &str = "Script";
const LOCAL_SCRIPT: &str = "LocalScript";
const MODULE_SCRIPT: &str = "ModuleScript";
const FOLDER: &str = "Folder";
const SOURCE: &str = "Source";

const INIT_SERVER_FILE: &str = "init.server.luau";
const INIT_MODULE_FILE: &str = "init.luau";
const SERVER_ENDING: &str = ".server.luau";
const CLIENT_ENDING: &str = ".client.luau";
const MODULE_ENDING: &str = ".luau";

struct FileRule {
    ending: &'static str,
    class: &'static str,
}

const FILE_RULES_LONGEST_ENDING_FIRST: [FileRule; 3] = [
    FileRule {
        ending: SERVER_ENDING,
        class: SCRIPT,
    },
    FileRule {
        ending: CLIENT_ENDING,
        class: LOCAL_SCRIPT,
    },
    FileRule {
        ending: MODULE_ENDING,
        class: MODULE_SCRIPT,
    },
];

struct InitRule {
    file_name: &'static str,
    class: &'static str,
}

const INIT_RULES_BY_PRECEDENCE: [InitRule; 2] = [
    InitRule {
        file_name: INIT_SERVER_FILE,
        class: SCRIPT,
    },
    InitRule {
        file_name: INIT_MODULE_FILE,
        class: MODULE_SCRIPT,
    },
];

struct Entry {
    path: PathBuf,
    file_name: String,
}

pub fn packed(folder: &Path) -> Result<Vec<u8>, String> {
    let root = folder_instance(folder, ROOT_NAME, &[TESTS_FOLDER])?;
    let dom = WeakDom::new(root);
    let mut bytes = Vec::new();
    rbx_binary::to_writer(&mut bytes, &dom, &[dom.root_ref()])
        .map_err(|error| format!("{}: {error}", folder.display()))?;
    Ok(bytes)
}

fn folder_instance(
    folder: &Path,
    name: &str,
    left_out: &[&str],
) -> Result<InstanceBuilder, String> {
    let init = INIT_RULES_BY_PRECEDENCE
        .iter()
        .find(|rule| folder.join(rule.file_name).is_file());
    let instance = match init {
        Some(rule) => InstanceBuilder::new(rule.class)
            .with_property(SOURCE, source(&folder.join(rule.file_name))?),
        None => InstanceBuilder::new(FOLDER),
    };

    let mut children = Vec::new();
    for entry in entries(folder)? {
        let is_init = init.is_some_and(|rule| rule.file_name == entry.file_name);
        if is_init
            || entry.file_name.starts_with(HIDDEN_PREFIX)
            || left_out.contains(&entry.file_name.as_str())
        {
            continue;
        }
        if entry.path.is_dir() {
            children.push(folder_instance(&entry.path, &entry.file_name, &[])?);
        } else if let Some(script) = file_instance(&entry)? {
            children.push(script);
        }
    }
    Ok(instance.with_name(name).with_children(children))
}

fn file_instance(entry: &Entry) -> Result<Option<InstanceBuilder>, String> {
    let matched = FILE_RULES_LONGEST_ENDING_FIRST.iter().find_map(|rule| {
        let name = entry.file_name.strip_suffix(rule.ending)?;
        Some(InstanceBuilder::new(rule.class).with_name(name))
    });
    match matched {
        Some(instance) => Ok(Some(instance.with_property(SOURCE, source(&entry.path)?))),
        None => Ok(None),
    }
}

fn entries(folder: &Path) -> Result<Vec<Entry>, String> {
    let listing = fs::read_dir(folder).map_err(|error| format!("{}: {error}", folder.display()))?;
    let mut entries = Vec::new();
    for item in listing {
        let path = item
            .map_err(|error| format!("{}: {error}", folder.display()))?
            .path();
        let file_name = path
            .file_name()
            .and_then(|file_name| file_name.to_str())
            .ok_or_else(|| format!("{}: the name isn't valid UTF-8", path.display()))?
            .to_string();
        entries.push(Entry { path, file_name });
    }
    entries.sort_by(|left, right| left.file_name.cmp(&right.file_name));
    Ok(entries)
}

fn source(file: &Path) -> Result<String, String> {
    let text = fs::read_to_string(file).map_err(|error| format!("{}: {error}", file.display()))?;
    let without_mark = text.strip_prefix(BYTE_ORDER_MARK).unwrap_or(&text);
    Ok(without_mark.replace(CRLF, LF))
}

#[cfg(test)]
mod tests {
    use super::*;
    use rbx_dom_weak::types::{Ref, Variant};

    fn write(folder: &Path, relative: &str, text: &str) {
        let file = folder.join(relative);
        fs::create_dir_all(file.parent().unwrap()).unwrap();
        fs::write(file, text).unwrap();
    }

    fn unpacked(folder: &Path) -> WeakDom {
        rbx_binary::from_reader(packed(folder).unwrap().as_slice()).unwrap()
    }

    fn outline(dom: &WeakDom) -> Vec<String> {
        let mut lines = Vec::new();
        for &child in dom.root().children() {
            outline_from(dom, child, 0, &mut lines);
        }
        lines
    }

    fn outline_from(dom: &WeakDom, referent: Ref, depth: usize, lines: &mut Vec<String>) {
        let instance = dom.get_by_ref(referent).unwrap();
        lines.push(format!(
            "{}{} {}",
            "  ".repeat(depth),
            instance.class,
            instance.name
        ));
        for &child in instance.children() {
            outline_from(dom, child, depth + 1, lines);
        }
    }

    fn source_at(dom: &WeakDom, names: &[&str]) -> String {
        let mut referent = dom.root_ref();
        for name in names {
            referent = *dom
                .get_by_ref(referent)
                .unwrap()
                .children()
                .iter()
                .find(|&&child| dom.get_by_ref(child).unwrap().name == *name)
                .unwrap_or_else(|| panic!("no instance named {name}"));
        }
        match dom
            .get_by_ref(referent)
            .unwrap()
            .properties
            .get(&SOURCE.into())
        {
            Some(Variant::String(source)) => source.clone(),
            other => panic!("{names:?} has no string Source: {other:?}"),
        }
    }

    #[test]
    fn a_folder_without_an_init_file_becomes_a_folder_named_tether() {
        let folder = tempfile::tempdir().unwrap();
        write(folder.path(), "Frame.luau", "return {}");

        assert_eq!(
            outline(&unpacked(folder.path())),
            ["Folder Tether", "  ModuleScript Frame"]
        );
    }

    #[test]
    fn a_folder_with_an_init_server_script_becomes_that_script() {
        let folder = tempfile::tempdir().unwrap();
        write(
            folder.path(),
            "init.server.luau",
            "require(\"@self/Session\")",
        );
        write(folder.path(), "Session.luau", "return {}");

        let dom = unpacked(folder.path());

        assert_eq!(outline(&dom), ["Script Tether", "  ModuleScript Session"]);
        assert_eq!(source_at(&dom, &["Tether"]), "require(\"@self/Session\")");
    }

    #[test]
    fn a_folder_with_an_init_module_becomes_that_module() {
        let folder = tempfile::tempdir().unwrap();
        write(folder.path(), "Session/init.luau", "return 1");
        write(folder.path(), "Session/Queue.luau", "return 2");

        let dom = unpacked(folder.path());

        assert_eq!(
            outline(&dom),
            [
                "Folder Tether",
                "  ModuleScript Session",
                "    ModuleScript Queue"
            ]
        );
        assert_eq!(source_at(&dom, &["Tether", "Session"]), "return 1");
        assert_eq!(source_at(&dom, &["Tether", "Session", "Queue"]), "return 2");
    }

    #[test]
    fn an_init_server_script_wins_over_an_init_module_in_the_same_folder() {
        let folder = tempfile::tempdir().unwrap();
        write(folder.path(), "init.server.luau", "server");
        write(folder.path(), "init.luau", "module");

        let dom = unpacked(folder.path());

        assert_eq!(outline(&dom), ["Script Tether", "  ModuleScript init"]);
        assert_eq!(source_at(&dom, &["Tether"]), "server");
    }

    #[test]
    fn each_file_ending_names_the_class_of_its_script() {
        let folder = tempfile::tempdir().unwrap();
        write(folder.path(), "Module.luau", "module");
        write(folder.path(), "Server.server.luau", "server");
        write(folder.path(), "Client.client.luau", "client");

        let dom = unpacked(folder.path());

        assert_eq!(
            outline(&dom),
            [
                "Folder Tether",
                "  LocalScript Client",
                "  ModuleScript Module",
                "  Script Server"
            ]
        );
        assert_eq!(source_at(&dom, &["Tether", "Module"]), "module");
        assert_eq!(source_at(&dom, &["Tether", "Server"]), "server");
        assert_eq!(source_at(&dom, &["Tether", "Client"]), "client");
    }

    #[test]
    fn sub_folders_nest_in_file_name_order_alongside_files() {
        let folder = tempfile::tempdir().unwrap();
        write(folder.path(), "Walk.luau", "");
        write(folder.path(), "Apply.luau", "");
        write(folder.path(), "Bridge/Socket.luau", "");
        write(folder.path(), "Bridge/Frame.luau", "");
        write(folder.path(), "Bridge/Deep/Leaf.luau", "");
        write(folder.path(), "Capture.luau", "");

        assert_eq!(
            outline(&unpacked(folder.path())),
            [
                "Folder Tether",
                "  ModuleScript Apply",
                "  Folder Bridge",
                "    Folder Deep",
                "      ModuleScript Leaf",
                "    ModuleScript Frame",
                "    ModuleScript Socket",
                "  ModuleScript Capture",
                "  ModuleScript Walk"
            ]
        );
    }

    #[test]
    fn tests_hidden_entries_and_other_files_are_left_out() {
        let folder = tempfile::tempdir().unwrap();
        write(folder.path(), "Tests/Frame.spec.luau", "");
        write(folder.path(), ".hidden.luau", "");
        write(folder.path(), ".git/Config.luau", "");
        write(folder.path(), "README.md", "");
        write(folder.path(), "Frame.lua", "");
        write(folder.path(), "Frame.luau", "");

        assert_eq!(
            outline(&unpacked(folder.path())),
            ["Folder Tether", "  ModuleScript Frame"]
        );
    }

    #[test]
    fn a_tests_folder_below_the_top_is_kept() {
        let folder = tempfile::tempdir().unwrap();
        write(folder.path(), "Bridge/Tests/Case.luau", "");

        assert_eq!(
            outline(&unpacked(folder.path())),
            [
                "Folder Tether",
                "  Folder Bridge",
                "    Folder Tests",
                "      ModuleScript Case"
            ]
        );
    }

    #[test]
    fn sources_lose_their_byte_order_mark_and_carriage_returns() {
        let folder = tempfile::tempdir().unwrap();
        write(
            folder.path(),
            "Frame.luau",
            "\u{feff}local a = 1\r\nreturn a\r\n",
        );

        assert_eq!(
            source_at(&unpacked(folder.path()), &["Tether", "Frame"]),
            "local a = 1\nreturn a\n"
        );
    }

    #[test]
    fn packing_twice_gives_the_same_bytes() {
        let folder = tempfile::tempdir().unwrap();
        write(folder.path(), "init.server.luau", "");
        write(folder.path(), "Bridge/Frame.luau", "");
        write(folder.path(), "Walk.luau", "");

        assert_eq!(
            packed(folder.path()).unwrap(),
            packed(folder.path()).unwrap()
        );
    }

    #[test]
    fn a_missing_folder_is_an_error_naming_it() {
        let folder = tempfile::tempdir().unwrap();
        let missing = folder.path().join("missing");

        let problem = packed(&missing).unwrap_err();

        assert!(problem.contains(&missing.display().to_string()));
    }
}
