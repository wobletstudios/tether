use crate::generate::{self, Extras, Mix, Recipe};
use crate::grafts;
use crate::run::{self, Launch, Offer, Session};
use crate::splice::{self, Graft};
use rbx_binary::CompressionType;
use rbx_dom_weak::types::{Attributes, Ref, SharedString};
use rbx_dom_weak::{InstanceBuilder, WeakDom};
use std::collections::{BTreeMap, BTreeSet};
use std::env;
use std::fs;
use std::path::Path;
use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};
use tiny_http::Server;

const STUDIO: &str = "/Applications/RobloxStudio.app/Contents/MacOS/RobloxStudio";

const FOLDER: &str = "out/launch";

const KEY_ATTRIBUTE: &str = "TetherLaunch";

const GENERATED: [(&str, &[(&str, usize)]); 2] = [
    (
        "Workspace",
        &[("Part", 200), ("MeshPart", 50), ("Folder", 10)],
    ),
    (
        "ReplicatedStorage",
        &[
            ("ModuleScript", 50),
            ("Script", 20),
            ("LocalScript", 20),
            ("Folder", 20),
        ],
    ),
];

const SECONDS_TO_WATCH_A_SECOND_LAUNCH: u64 = 40;

const GRAFTED_UNDER: [&[&str]; 2] = [&["Workspace"], &["ReplicatedStorage", "Grafts", "Inner"]];

const REBUILT_BY_RBX_BINARY: &str = "ThroughRbxBinary";

const ONLY_UNDER_WORKSPACE: [&str; 3] = ["Terrain", "pointerAcross", "targetAcross"];

enum Place {
    Generated,
    FromUploads,
    Spliced,
}

struct Opened {
    file: &'static str,
    bytes: Vec<u8>,
    offer: Offer,
}

pub fn run(arguments: &[String]) -> Result<(), String> {
    let place = match arguments {
        [] => Place::Generated,
        [word] if word == "again" => Place::FromUploads,
        [word] if word == "spliced" => Place::Spliced,
        _ => return Err("launch takes nothing, again or spliced".to_string()),
    };
    if !Path::new(STUDIO).exists() {
        return Err(format!("Studio is not at {STUDIO}"));
    }

    let key = format!(
        "{:x}",
        SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_err(|error| error.to_string())?
            .as_nanos()
    );
    let folder = env::current_dir()
        .map_err(|error| error.to_string())?
        .join(FOLDER);
    fs::create_dir_all(&folder).map_err(|error| format!("{}: {error}", folder.display()))?;

    let built_offer = || Offer {
        experiment: "built".to_string(),
        arguments: Vec::new(),
    };
    let opened = match place {
        Place::Generated => Opened {
            file: "TetherHarness.rbxl",
            bytes: build(&key)?,
            offer: built_offer(),
        },
        Place::FromUploads => Opened {
            file: "TetherHarnessAgain.rbxl",
            bytes: rebuild(&key, &folder)?,
            offer: built_offer(),
        },
        Place::Spliced => spliced(&key)?,
    };
    let bytes = opened.bytes;
    let place_file = folder.join(opened.file);
    fs::write(&place_file, &bytes).map_err(|error| format!("{}: {error}", place_file.display()))?;
    let built = rbx_binary::from_reader(bytes.as_slice()).map_err(|error| error.to_string())?;

    let server = Server::http(("127.0.0.1", run::PORT))
        .map_err(|error| format!("port {}: {error}", run::PORT))?;
    let mut session = Session::new(opened.offer);
    session.launch = Some(Launch {
        key,
        built,
        first_seen: None,
        read_on_first_line: false,
        clients: BTreeSet::new(),
        uploads: BTreeMap::new(),
    });

    let launched = Instant::now();
    let mut studio = open(&place_file)?;
    eprintln!(
        "launched Studio on {}; waiting for its plugin",
        place_file.display()
    );

    let outcome = loop {
        let request = server.recv().map_err(|error| error.to_string())?;
        run::serve(&mut session, request)?;
        if let Some(outcome) = session.outcome.take() {
            break outcome;
        }
    };

    let Some(launch) = &session.launch else {
        return Err("the launch was lost".to_string());
    };
    if let Some(first_seen) = launch.first_seen {
        println!(
            "the plugin's first request came {:.1} s after the launch",
            first_seen.duration_since(launched).as_secs_f32()
        );
    }
    println!(
        "the launch key was readable on the plugin's first line: {}",
        launch.read_on_first_line
    );
    for line in &outcome.lines {
        println!("{line}");
    }
    println!("the process that was started: {}", state(&mut studio));
    println!("beside the place while it is open: {}", beside(&folder));

    if !matches!(place, Place::Generated) {
        return finish(outcome.ok);
    }
    for (service, upload) in &launch.uploads {
        let file = folder.join(format!("{service}.rbxm"));
        fs::write(&file, upload).map_err(|error| format!("{}: {error}", file.display()))?;
    }

    let before = clients(&session);
    let mut second = open(&place_file)?;
    let deadline = Instant::now() + Duration::from_secs(SECONDS_TO_WATCH_A_SECOND_LAUNCH);
    while Instant::now() < deadline {
        if let Some(request) = server
            .recv_timeout(Duration::from_millis(500))
            .map_err(|error| error.to_string())?
        {
            run::serve(&mut session, request)?;
        }
    }
    println!(
        "a second launch of the same file: {} window(s) held the key before, {} after {} s",
        before,
        clients(&session),
        SECONDS_TO_WATCH_A_SECOND_LAUNCH
    );
    println!(
        "the second process that was started: {}",
        state(&mut second)
    );
    println!("the first process now: {}", state(&mut studio));

    finish(outcome.ok)
}

fn finish(ok: bool) -> Result<(), String> {
    if ok {
        Ok(())
    } else {
        Err("the experiment in the launched window failed".to_string())
    }
}

fn build(key: &str) -> Result<Vec<u8>, String> {
    written(&generated(key)?)
}

fn spliced(key: &str) -> Result<Opened, String> {
    let mut dom = generated(key)?;
    let storage = service_in(&dom, "ReplicatedStorage")?;
    let holder = dom.insert(storage, InstanceBuilder::new("Folder").with_name("Grafts"));
    dom.insert(holder, InstanceBuilder::new("Folder").with_name("Inner"));
    let rebuilt = dom.insert(
        holder,
        InstanceBuilder::new("Folder").with_name(REBUILT_BY_RBX_BINARY),
    );
    let stored = grafts::names()?;
    for name in &stored {
        if ONLY_UNDER_WORKSPACE.contains(&name.as_str()) {
            continue;
        }
        let mut read = rbx_binary::from_reader(grafts::get(name)?.as_slice())
            .map_err(|error| format!("{name}: {error}"))?;
        let root = read.root().children()[0];
        if let Some(root) = read.get_by_ref_mut(root) {
            root.name = name.clone();
        }
        read.transfer(root, &mut dom, rebuilt);
    }
    let workspace = service_in(&dom, "Workspace")?;
    dom.insert(
        workspace,
        InstanceBuilder::new("MeshPart")
            .with_name("EmptySharedStringFromRbxBinary")
            .with_property("PhysicalConfigData", SharedString::new(Vec::new())),
    );
    let base = written(&dom)?;

    let mut grafts = Vec::new();
    let mut paths = Vec::new();
    for name in stored {
        let bytes = grafts::get(&name)?;
        let parents = if ONLY_UNDER_WORKSPACE.contains(&name.as_str()) {
            &GRAFTED_UNDER[..1]
        } else {
            &GRAFTED_UNDER[..]
        };
        for under in parents {
            paths.push(format!("{}/{name}", under.join("/")));
            grafts.push(Graft {
                under: under.iter().map(|name| name.to_string()).collect(),
                name: name.clone(),
                bytes: bytes.clone(),
            });
        }
    }
    Ok(Opened {
        file: "TetherSpliced.rbxl",
        bytes: splice::splice(&base, &grafts)?,
        offer: Offer {
            experiment: "spliced".to_string(),
            arguments: paths,
        },
    })
}

fn generated(key: &str) -> Result<WeakDom, String> {
    let mut dom = services(key);
    for (service, mixes) in GENERATED {
        let recipe = Recipe {
            mixes: mixes
                .iter()
                .map(|&(class, count)| Mix {
                    class: class.to_string(),
                    count,
                })
                .collect(),
            compression: CompressionType::Lz4,
            extras: Extras {
                rich: true,
                mesh: true,
                ..Extras::default()
            },
        };
        let parent = service_in(&dom, service)?;
        dom.insert(parent, generate::generated(&recipe));
    }
    Ok(dom)
}

fn rebuild(key: &str, folder: &Path) -> Result<Vec<u8>, String> {
    let mut dom = services(key);
    for (service, _) in GENERATED {
        let file = folder.join(format!("{service}.rbxm"));
        let bytes = fs::read(&file).map_err(|error| format!("{}: {error}", file.display()))?;
        let mut uploaded =
            rbx_binary::from_reader(bytes.as_slice()).map_err(|error| error.to_string())?;
        let parent = service_in(&dom, service)?;
        for root in uploaded.root().children().to_vec() {
            uploaded.transfer(root, &mut dom, parent);
        }
    }
    written(&dom)
}

fn services(key: &str) -> WeakDom {
    let service = |class: &str| InstanceBuilder::new(class).with_name(class);
    let storage = service("ServerStorage").with_property(
        "Attributes",
        Attributes::new().with(KEY_ATTRIBUTE, key.to_string()),
    );
    WeakDom::new(
        InstanceBuilder::new("DataModel")
            .with_child(service("Workspace"))
            .with_child(service("ReplicatedStorage"))
            .with_child(storage),
    )
}

fn service_in(dom: &WeakDom, class: &str) -> Result<Ref, String> {
    dom.root()
        .children()
        .iter()
        .copied()
        .find(|&service| {
            dom.get_by_ref(service)
                .is_some_and(|found| found.class == class)
        })
        .ok_or(format!("the place has no {class}"))
}

fn written(dom: &WeakDom) -> Result<Vec<u8>, String> {
    let mut bytes = Vec::new();
    rbx_binary::to_writer(&mut bytes, dom, dom.root().children())
        .map_err(|error| error.to_string())?;
    Ok(bytes)
}

fn open(place: &Path) -> Result<Child, String> {
    Command::new(STUDIO)
        .args(["--task", "EditFile", "--localPlaceFile"])
        .arg(place)
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .map_err(|error| format!("{STUDIO}: {error}"))
}

fn state(process: &mut Child) -> String {
    match process.try_wait() {
        Ok(Some(status)) => format!("has exited, {status}"),
        Ok(None) => "is still running".to_string(),
        Err(error) => error.to_string(),
    }
}

fn beside(folder: &Path) -> String {
    let Ok(entries) = fs::read_dir(folder) else {
        return "the folder could not be read".to_string();
    };
    let mut names: Vec<String> = entries
        .filter_map(|entry| Some(entry.ok()?.file_name().to_string_lossy().into_owned()))
        .collect();
    names.sort();
    names.join(", ")
}

fn clients(session: &Session) -> usize {
    session
        .launch
        .as_ref()
        .map_or(0, |launch| launch.clients.len())
}

#[cfg(test)]
mod tests {
    use super::*;
    use rbx_dom_weak::types::Variant;

    fn generated_under(dom: &WeakDom, service: &str) -> usize {
        let service = dom.get_by_ref(service_in(dom, service).unwrap()).unwrap();
        let generated = dom.get_by_ref(service.children()[0]).unwrap();
        assert_eq!(generated.name, "Generated");
        generated.children().len()
    }

    #[test]
    fn the_built_place_holds_the_key_on_server_storage_and_both_generated_folders() {
        let dom = rbx_binary::from_reader(build("abc").unwrap().as_slice()).unwrap();

        let storage = dom
            .get_by_ref(service_in(&dom, "ServerStorage").unwrap())
            .unwrap();
        let Some(Variant::Attributes(attributes)) = storage.properties.get(&"Attributes".into())
        else {
            panic!("ServerStorage has no attributes");
        };
        assert_eq!(
            attributes.get(KEY_ATTRIBUTE),
            Some(&Variant::BinaryString(b"abc".to_vec().into()))
        );
        assert_eq!(generated_under(&dom, "Workspace"), 260);
        assert_eq!(generated_under(&dom, "ReplicatedStorage"), 110);
    }

    #[test]
    fn a_place_rebuilt_from_uploads_holds_what_was_uploaded() {
        let folder = env::temp_dir().join(format!("tether-harness-rebuild-{}", std::process::id()));
        fs::create_dir_all(&folder).unwrap();
        for (service, _) in GENERATED {
            let upload = InstanceBuilder::new("Folder")
                .with_name("Generated")
                .with_child(InstanceBuilder::new("Part").with_name(service));
            let dom = WeakDom::new(upload);
            let mut bytes = Vec::new();
            rbx_binary::to_writer(&mut bytes, &dom, &[dom.root_ref()]).unwrap();
            fs::write(folder.join(format!("{service}.rbxm")), bytes).unwrap();
        }

        let rebuilt = rebuild("abc", &folder);
        fs::remove_dir_all(&folder).unwrap();

        let dom = rbx_binary::from_reader(rebuilt.unwrap().as_slice()).unwrap();
        assert_eq!(generated_under(&dom, "Workspace"), 1);
        assert_eq!(generated_under(&dom, "ReplicatedStorage"), 1);
    }
}
