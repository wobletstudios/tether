use super::{Read, agrees_to, loaded, read, trace, warn_of_what_was_lost, written};
use crate::core::journal::Origin;
use crate::core::tree::{Applied, Tree};
use crate::core::{Authority, Core, Rejected};
use crate::files::{Files, watch};
use crate::project::Project;
use crate::server::client::{Built, Client, Mode, Receipt, Setting};
use crate::server::endpoint::{self, Event, Identity};
use crate::server::resume::Resumable;
use crate::sourcemap::{self, Listed};
use crate::{place, plugin, studio};
use std::collections::HashMap;
use std::io;
use std::path::PathBuf;
use std::sync::mpsc::{self, RecvTimeoutError};
use std::thread;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

const IDLE: Duration = Duration::from_secs(3600);
const WARN: &str = "warn";
const ERROR: &str = "error";

pub struct Serve {
    pub project: PathBuf,
    pub mode: Mode,
    pub authority: Authority,
    pub open: bool,
    pub sourcemap: Option<PathBuf>,
    pub listed: Listed,
    pub yes: bool,
    pub until_stdin_closes: bool,
}

pub struct Watched {
    pub project: PathBuf,
    pub output: PathBuf,
    pub listed: Listed,
}

enum Happened {
    Files(Vec<PathBuf>),
    Studio(Event),
    Stop,
}

struct Session<'a> {
    project: &'a Project,
    core: Core,
    files: Files<'a>,
    clients: HashMap<u32, Client>,
    resumable: Resumable,
    built: Option<Built>,
    mode: Mode,
    agrees_to_everything: bool,
    sourcemap: Option<Kept>,
    writes_were_waiting: bool,
}

struct Launch {
    place: PathBuf,
    key: String,
}

struct Kept {
    path: PathBuf,
    listed: Listed,
    map: sourcemap::Map,
    is_stale: bool,
}

pub fn serve(arguments: &Serve) -> Result<(), String> {
    let project = loaded(&arguments.project)?;
    if !project.is_a_place() {
        return Err(
            "`tether serve` needs a project whose tree is a place (`\"$className\": \"DataModel\"`)"
                .to_string(),
        );
    }
    let Read { core, files } = read(&project, arguments.authority)?;
    warn_of_what_was_lost(&project, &files);

    let (report, inbox) = mpsc::channel();
    let stop = report.clone();
    ctrlc::set_handler(move || {
        let _ = stop.send(Happened::Stop);
    })
    .map_err(|error| format!("cannot catch Ctrl+C: {error}"))?;
    if arguments.until_stdin_closes {
        let stop = report.clone();
        thread::spawn(move || {
            let _ = io::copy(&mut io::stdin().lock(), &mut io::sink());
            let _ = stop.send(Happened::Stop);
        });
    }
    let _watch = match arguments.mode {
        Mode::Studio => None,
        Mode::TwoWay | Mode::Files => {
            let report = report.clone();
            Some(watch::start(&files.watched(), move |paths| {
                let _ = report.send(Happened::Files(paths));
            })?)
        }
    };
    let launch = if arguments.open {
        launch(&project)?
    } else {
        None
    };
    let endpoint = endpoint::start(
        Identity {
            project: project.name.clone(),
            key: project.key(),
            launch: launch.as_ref().map(|launch| launch.key.clone()),
        },
        move |event| {
            let _ = report.send(Happened::Studio(event));
        },
    )?;
    let built = match launch {
        Some(launch) => Some(opened(&core, launch, endpoint.port)?),
        None => None,
    };
    println!(
        "Serving {} on port {} ({} sync). Press Ctrl+C to stop.",
        project.name,
        endpoint.port,
        arguments.mode.name()
    );

    let mut session = Session {
        project: &project,
        core,
        files,
        clients: HashMap::new(),
        resumable: Resumable::new(),
        built,
        mode: arguments.mode,
        agrees_to_everything: arguments.yes,
        sourcemap: arguments
            .sourcemap
            .clone()
            .map(|path| Kept::at(path, arguments.listed)),
        writes_were_waiting: false,
    };
    session.keep_the_sourcemap();
    loop {
        let wait = session
            .files
            .next_write()
            .map_or(IDLE, |due| due.saturating_duration_since(Instant::now()));
        match inbox.recv_timeout(wait) {
            Ok(Happened::Files(paths)) => session.files_changed(&paths),
            Ok(Happened::Studio(event)) => session.studio(event),
            Ok(Happened::Stop) => {
                session.write_what_is_waiting();
                session.keep_the_sourcemap();
                println!("Stopped.");
                return Ok(());
            }
            Err(RecvTimeoutError::Timeout) => {}
            Err(RecvTimeoutError::Disconnected) => {
                return Err("tether stopped listening".to_string());
            }
        }
        session.write_what_is_due();
        session.tell_whether_writes_wait();
        session.keep_the_sourcemap();
    }
}

pub fn keep_a_sourcemap(arguments: &Watched) -> Result<(), String> {
    let project = loaded(&arguments.project)?;
    let Read { core, files } = read(&project, Authority::Files)?;
    let (report, inbox) = mpsc::channel();
    let _watch = watch::start(&files.watched(), move |paths| {
        let _ = report.send(paths);
    })?;
    let mut session = Session {
        project: &project,
        core,
        files,
        clients: HashMap::new(),
        resumable: Resumable::new(),
        built: None,
        mode: Mode::Files,
        agrees_to_everything: false,
        sourcemap: Some(Kept::at(arguments.output.clone(), arguments.listed)),
        writes_were_waiting: false,
    };
    session.keep_the_sourcemap();
    println!(
        "Keeping {} up to date. Press Ctrl+C to stop.",
        arguments.output.display()
    );
    for paths in inbox {
        session.files_changed(&paths);
        session.keep_the_sourcemap();
    }
    Ok(())
}

/// Says which change from Studio was put back because the tree did not take it, when there is
/// anything to say: a change to an instance that is gone needs no word.
fn unkept(tree: &Tree, rejected: &Rejected) -> Option<String> {
    let what = match rejected {
        Rejected::Set { id, property } => {
            format!("Studio's change to {}.{property}", tree.path(*id))
        }
        Rejected::Rename { id } => format!("Studio's rename of {}", tree.path(*id)),
        Rejected::Removal { id } => format!("Studio's removal of {}", tree.path(*id)),
        Rejected::Move { id } => format!("Studio's move of {}", tree.path(*id)),
        Rejected::Addition { name, .. } => format!("{name}, added in Studio,"),
        Rejected::Missing { .. } => return None,
    };
    Some(format!(
        "{what} was not kept, since it conflicted with a newer change or the files cannot hold it, so it was put back"
    ))
}

/// Picks where `--open` builds the place and the key that marks it, or nothing when Studio
/// already has that place open.
fn launch(project: &Project) -> Result<Option<Launch>, String> {
    let place = studio::cached_place(project.key(), &project.name)?;
    if studio::holds_open(&place) {
        println!(
            "Studio already has {} open, so it was left as it is.",
            place.display()
        );
        return Ok(None);
    }
    let since_the_epoch = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |since| since.as_nanos());
    Ok(Some(Launch {
        key: format!("{:x}-{since_the_epoch:x}", std::process::id()),
        place,
    }))
}

/// Builds the place that carries the launch key and the port `serve` listens on, and opens it
/// in Studio.
fn opened(core: &Core, launch: Launch, port: u16) -> Result<Built, String> {
    written(
        &launch.place,
        &place::built_to_launch(&core.tree, &launch.key, port)?,
    )?;
    if !studio::plugins_folder()?.join(plugin::FILE_NAME).exists() {
        println!(
            "The Studio plugin is not installed. Run `tether plugin install`, then restart Studio."
        );
    }
    studio::open(&launch.place)?;
    println!("Opened {} in Studio.", launch.place.display());
    Ok(Built {
        key: launch.key,
        revision: core.journal.revision(),
        claimed: false,
    })
}

impl Kept {
    fn at(path: PathBuf, listed: Listed) -> Kept {
        Kept {
            path,
            listed,
            map: sourcemap::Map::default(),
            is_stale: true,
        }
    }
}

impl Session<'_> {
    fn files_changed(&mut self, paths: &[PathBuf]) {
        let changes = self
            .files
            .changed(paths, &self.core.tree, self.core.journal.revision());
        for note in &changes.notes {
            self.say(WARN, note);
        }
        for mut change in changes.changes {
            trace::patch("files", &change.patch, &change.fragment, &self.core.tree);
            let accepted = self.core.accept(
                Origin::Files,
                change.base,
                change.patch,
                &mut change.fragment,
            );
            self.files.settled(
                &self.core.tree,
                change.arriving,
                &accepted.applied,
                self.core.journal.revision(),
            );
            trace::rejected("files", &accepted.rejected, &self.core.tree);
            self.files
                .restore(&self.core.tree, &accepted.rejected, Instant::now());
            self.forward(&accepted.applied);
        }
    }

    fn studio(&mut self, event: Event) {
        match event {
            Event::Opened { client, outbox } => {
                self.clients.insert(client, Client::new(client, outbox));
            }
            Event::Closed { client } => {
                if let Some(client) = self.clients.remove(&client) {
                    if client.is_live() {
                        println!("Studio disconnected.");
                    }
                    self.resumable.keep(client);
                }
            }
            Event::Message { client, bytes } => self.heard(client, &bytes),
        }
    }

    fn heard(&mut self, number: u32, bytes: &[u8]) {
        let another_is_live = self
            .clients
            .iter()
            .any(|(&other, client)| other != number && client.is_live());
        let Some(client) = self.clients.get_mut(&number) else {
            return;
        };
        let was_live = client.is_live();
        let files = &self.files;
        let tree = &self.core.tree;
        let setting = Setting {
            project: &self.project.name,
            mode: self.mode,
            authority: self.core.authority,
            built: self.built.as_mut(),
            another_is_live,
            unrecorded: &|id| files.is_unrecorded(tree, id),
            resumable: &mut self.resumable,
        };
        let proposal = match client.received(bytes, &self.core.tree, &self.core.journal, setting) {
            Ok(proposal) => proposal,
            Err(problem) => {
                eprintln!("error: Studio: {problem}");
                client.notice(ERROR, problem);
                self.clients.remove(&number);
                return;
            }
        };

        if let Some(mut proposal) = proposal {
            trace::patch(
                "Studio",
                &proposal.patch,
                &proposal.fragment,
                &self.core.tree,
            );
            let fitted =
                self.files
                    .fitted(&self.core.tree, &mut proposal.patch, &proposal.fragment);
            let is_the_first_sync = matches!(proposal.receipt, Receipt::First(_));
            if is_the_first_sync
                && !self.agrees_to_everything
                && !agrees_to(
                    self.project,
                    &self.files.at_stake(&self.core.tree, &proposal.patch),
                    "Studio's place differs from the files, and Studio wins the first sync.",
                    "Pass --yes to allow it, or --auth files to keep the files.",
                )
            {
                if let Some(client) = self.clients.remove(&number) {
                    client.notice(
                        ERROR,
                        "The first sync was declined in the terminal, so nothing was changed."
                            .to_string(),
                    );
                }
                return;
            }
            let Some(client) = self.clients.get_mut(&number) else {
                return;
            };
            let accepted = self.core.accept(
                client.origin(),
                proposal.base,
                proposal.patch,
                &mut proposal.fragment,
            );
            let rejected: Vec<Rejected> = accepted
                .rejected
                .iter()
                .chain(&fitted.rejected)
                .cloned()
                .collect();
            trace::rejected("Studio", &rejected, &self.core.tree);
            client.settled(
                proposal.receipt,
                &self.core.tree,
                &rejected,
                self.core.journal.revision(),
            );
            let unkept = accepted
                .rejected
                .iter()
                .filter_map(|rejected| unkept(&self.core.tree, rejected));
            for note in fitted.notes.into_iter().chain(unkept) {
                eprintln!("{WARN}: {note}");
                client.notice(WARN, note);
            }
            self.files
                .reflect(&self.core.tree, &accepted.applied, Instant::now());
            self.forward(&accepted.applied);
        }

        let is_live = self
            .clients
            .get(&number)
            .is_some_and(|client| client.is_live());
        if is_live && !was_live {
            println!("Studio connected.");
        }
    }

    fn forward(&mut self, applied: &Applied) {
        if applied.is_empty() {
            return;
        }
        if let Some(entry) = self.core.journal.latest() {
            for client in self.clients.values_mut() {
                client.entry(entry, &self.core.tree);
            }
        }
        let Some(kept) = &mut self.sourcemap else {
            return;
        };
        let tree = &self.core.tree;
        let is_listed = |id| kept.listed == Listed::Everything || kept.map.ids.contains(&id);
        let changes_the_map =
            applied.added.iter().any(|&id| {
                kept.listed == Listed::Everything || sourcemap::holds_a_script(tree, id)
            }) || applied.removed.iter().any(|removed| is_listed(removed.id))
                || applied.moved.iter().any(|moved| is_listed(moved.id))
                || applied
                    .updated
                    .iter()
                    .any(|changed| changed.renamed_from.is_some() && is_listed(changed.id));
        if changes_the_map {
            kept.is_stale = true;
        }
    }

    /// Writes the files whose wait is over.
    fn write_what_is_due(&mut self) {
        if self
            .files
            .next_write()
            .is_some_and(|due| due <= Instant::now())
        {
            self.write_what_is_waiting();
        }
    }

    /// Writes every file waiting to be written, due or not.
    fn write_what_is_waiting(&mut self) {
        if self.files.next_write().is_none() {
            return;
        }
        let written = self
            .files
            .write(&self.core.tree, self.core.journal.revision());
        for note in &written.notes {
            self.say(WARN, note);
        }
        for path in &written.written {
            trace::line(|| format!("wrote {}", path.display()));
        }
        for path in &written.deleted {
            trace::line(|| format!("deleted {}", path.display()));
        }
        for path in &written.respelled {
            trace::line(|| format!("respelled {}", path.display()));
        }
        let Some(kept) = &mut self.sourcemap else {
            return;
        };
        let files = &self.files;
        let changes_the_map = written
            .written
            .iter()
            .chain(&written.deleted)
            .chain(&written.respelled)
            .any(|path| {
                kept.listed == Listed::Everything
                    || kept.map.paths.contains(path)
                    || files
                        .held_at(path)
                        .is_some_and(|id| kept.map.ids.contains(&id))
            });
        if changes_the_map {
            kept.is_stale = true;
        }
    }

    fn keep_the_sourcemap(&mut self) {
        let Some(kept) = &mut self.sourcemap else {
            return;
        };
        if !kept.is_stale {
            return;
        }
        kept.is_stale = false;
        let map = sourcemap::written(
            &self.core.tree,
            &self.project.folder,
            &|id| self.files.paths(id),
            kept.listed,
        );
        if map.text == kept.map.text {
            kept.map = map;
            return;
        }
        match written(&kept.path, map.text.as_bytes()) {
            Ok(()) => kept.map = map,
            Err(problem) => eprintln!("warning: {problem}"),
        }
    }

    /// Tells each live window when changes start or stop waiting to be written, so it can show
    /// that the files are behind.
    fn tell_whether_writes_wait(&mut self) {
        let waiting = self.files.next_write().is_some();
        if waiting == self.writes_were_waiting {
            return;
        }
        self.writes_were_waiting = waiting;
        for client in self.clients.values().filter(|client| client.is_live()) {
            client.writing(waiting);
        }
    }

    fn say(&self, level: &'static str, text: &str) {
        eprintln!("{level}: {text}");
        for client in self.clients.values().filter(|client| client.is_live()) {
            client.notice(level, text.to_string());
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::binary::{self, Packing};
    use crate::core::tree::tests::named;
    use crate::files::forms::json_model::tests::read_back;
    use crate::files::read::tests::{laid_out, model, project};
    use crate::files::tests::{PROJECT, SHARED};
    use crate::wire;
    use rbx_dom_weak::types::Variant;
    use rbx_dom_weak::{InstanceBuilder, WeakDom};
    use serde_json::{Value, json};
    use std::fs;
    use std::sync::mpsc::Receiver;

    const WINDOW: u32 = 1;

    struct Heard {
        header: Value,
        payload: Vec<u8>,
    }

    fn session(project: &Project, authority: Authority) -> Session<'_> {
        let Read { core, files } = read(project, authority).unwrap();
        Session {
            project,
            core,
            files,
            clients: HashMap::new(),
            resumable: Resumable::new(),
            built: None,
            mode: Mode::TwoWay,
            agrees_to_everything: true,
            sourcemap: None,
            writes_were_waiting: false,
        }
    }

    #[test]
    fn the_sourcemap_of_scripts_is_rebuilt_only_for_a_change_that_reaches_a_script() {
        let folder = laid_out(&[("src/Maths.luau", b"return 1")]);
        let project = project(&folder, PROJECT);
        let mut session = session(&project, Authority::Studio);
        let map = folder.path().join("sourcemap.json");
        session.sourcemap = Some(Kept::at(map.clone(), Listed::Scripts));
        session.keep_the_sourcemap();
        assert!(fs::read_to_string(&map).unwrap().contains("Maths"));
        let root = folder.path().canonicalize().unwrap();

        fs::write(
            folder.path().join("src/Brick.rbxm"),
            model(InstanceBuilder::new("Part")),
        )
        .unwrap();
        session.files_changed(&[root.join("src/Brick.rbxm")]);
        assert!(!session.sourcemap.as_ref().unwrap().is_stale);

        fs::write(folder.path().join("src/Vectors.luau"), "return 2").unwrap();
        session.files_changed(&[root.join("src/Vectors.luau")]);
        assert!(session.sourcemap.as_ref().unwrap().is_stale);
        session.keep_the_sourcemap();
        let text = fs::read_to_string(&map).unwrap();
        assert!(text.contains("Vectors") && !text.contains("Brick"));
    }

    fn opened(session: &mut Session) -> Receiver<Vec<u8>> {
        let (outbox, sent) = mpsc::channel();
        session.studio(Event::Opened {
            client: WINDOW,
            outbox,
        });
        sent
    }

    fn says(session: &mut Session, header: Value, payload: &[u8]) {
        session.studio(Event::Message {
            client: WINDOW,
            bytes: wire::encoded(&header, payload),
        });
    }

    fn heard(sent: &Receiver<Vec<u8>>) -> Vec<Heard> {
        sent.try_iter()
            .map(|bytes| {
                let frame: wire::Frame<Value> = wire::decoded(&bytes).unwrap();
                Heard {
                    header: frame.header,
                    payload: frame.payload,
                }
            })
            .collect()
    }

    fn uploads(session: &mut Session, shared: InstanceBuilder) {
        let dom = WeakDom::new(shared);
        let shape: Vec<usize> = dom
            .descendants()
            .map(|instance| instance.children().len())
            .collect();
        let payload = binary::write(&dom, &[dom.root_ref()], Packing::Plain).unwrap();
        let storage = named(&session.core.tree, "game.ReplicatedStorage");
        says(
            session,
            json!({ "type": "tree", "anchors": [{ "id": storage, "found": true, "roots": [
                { "name": "Shared", "class": "Folder", "shape": shape }
            ] }] }),
            &[],
        );
        says(
            session,
            json!({
                "type": "fetched",
                "delivery": wire::delivery_of(&dom, &[(dom.root_ref(), 0)], payload.len()),
            }),
            &payload,
        );
    }

    fn shared_in_studio() -> InstanceBuilder {
        InstanceBuilder::new("Folder")
            .with_name("Shared")
            .with_property("Archivable", false)
            .with_child(
                InstanceBuilder::new("ModuleScript")
                    .with_name("Maths")
                    .with_property("Source", "return 9\n"),
            )
            .with_child(InstanceBuilder::new("Part").with_name("Brick"))
    }

    #[test]
    fn a_first_sync_studio_wins_brings_studio_into_the_files() {
        let folder = laid_out(&[("src/Maths.luau", b"return 1\n"), ("src/Old.luau", b"")]);
        let project = project(&folder, PROJECT);
        let mut session = session(&project, Authority::Studio);
        let sent = opened(&mut session);

        says(
            &mut session,
            json!({ "type": "hello", "protocol": wire::PROTOCOL }),
            &[],
        );
        uploads(&mut session, shared_in_studio());
        session
            .files
            .write(&session.core.tree, session.core.journal.revision());

        let kinds: Vec<String> = heard(&sent)
            .iter()
            .map(|heard| heard.header["type"].as_str().unwrap().to_string())
            .collect();
        assert_eq!(kinds, ["welcome", "pull", "fetch", "bind", "joined"]);
        assert_eq!(
            fs::read_to_string(folder.path().join("src/Maths.luau")).unwrap(),
            "return 9\n"
        );
        assert!(folder.path().join("src/Brick.model.json").exists());
        assert!(!folder.path().join("src/Old.luau").exists());
    }

    #[test]
    fn a_saved_file_reaches_studio_and_a_studio_change_reaches_the_file() {
        let folder = laid_out(&[("src/Maths.luau", b"return 9\n")]);
        let project = project(&folder, PROJECT);
        let mut session = session(&project, Authority::Studio);
        let sent = opened(&mut session);
        says(
            &mut session,
            json!({ "type": "hello", "protocol": wire::PROTOCOL }),
            &[],
        );
        uploads(&mut session, shared_in_studio());
        session
            .files
            .write(&session.core.tree, session.core.journal.revision());
        heard(&sent);
        let maths = named(&session.core.tree, &format!("{SHARED}.Maths"));
        let brick = named(&session.core.tree, &format!("{SHARED}.Brick"));

        let saved = folder.path().canonicalize().unwrap().join("src/Maths.luau");
        fs::write(&saved, "return 10\n").unwrap();
        session.files_changed(&[saved]);

        let patches = heard(&sent);
        assert_eq!(patches.len(), 1);
        assert_eq!(
            patches[0].header["updated"],
            json!([{ "id": maths, "source": "return 10\n" }])
        );
        assert!(patches[0].payload.is_empty());

        let copy = WeakDom::new(
            InstanceBuilder::new("Part")
                .with_name("Brick")
                .with_property("Anchored", true),
        );
        let base = session.core.journal.revision();
        let payload = binary::write(&copy, &[copy.root_ref()], Packing::Plain).unwrap();
        says(
            &mut session,
            json!({
                "type": "change", "base": base, "seq": 1,
                "updated": [{ "id": brick, "carrier": 0 }],
                "delivery": { "count": 1, "segments": [payload.len()], "pieces": [{ "at": 0 }] }
            }),
            &payload,
        );
        session
            .files
            .write(&session.core.tree, session.core.journal.revision());

        assert_eq!(heard(&sent)[0].header["type"], "settled");
        let written = read_back(&folder.path().join("src/Brick.model.json"));
        let brick = written.root();
        assert_eq!(
            brick.properties.get(&"Anchored".into()),
            Some(&Variant::Bool(true))
        );
    }

    #[test]
    fn a_live_window_hears_when_writes_start_and_stop_waiting() {
        let folder = laid_out(&[("src/Maths.luau", b"return 9\n")]);
        let project = project(&folder, PROJECT);
        let mut session = session(&project, Authority::Studio);
        let sent = opened(&mut session);
        says(
            &mut session,
            json!({ "type": "hello", "protocol": wire::PROTOCOL }),
            &[],
        );
        uploads(&mut session, shared_in_studio());
        session.write_what_is_waiting();
        session.tell_whether_writes_wait();
        heard(&sent);
        let brick = named(&session.core.tree, &format!("{SHARED}.Brick"));
        let copy = WeakDom::new(
            InstanceBuilder::new("Part")
                .with_name("Brick")
                .with_property("Anchored", true),
        );
        let base = session.core.journal.revision();
        let payload = binary::write(&copy, &[copy.root_ref()], Packing::Plain).unwrap();
        says(
            &mut session,
            json!({
                "type": "change", "base": base, "seq": 1,
                "updated": [{ "id": brick, "carrier": 0 }],
                "delivery": { "count": 1, "segments": [payload.len()], "pieces": [{ "at": 0 }] }
            }),
            &payload,
        );
        heard(&sent);

        session.tell_whether_writes_wait();
        session.tell_whether_writes_wait();
        let waiting: Vec<Value> = heard(&sent).into_iter().map(|heard| heard.header).collect();
        assert_eq!(waiting, [json!({ "type": "writing", "waiting": true })]);

        session.write_what_is_waiting();
        session.tell_whether_writes_wait();
        let written: Vec<Value> = heard(&sent).into_iter().map(|heard| heard.header).collect();
        assert_eq!(written, [json!({ "type": "writing", "waiting": false })]);
    }

    #[test]
    fn a_window_whose_socket_drops_resumes_on_a_new_one_and_hears_what_the_files_changed() {
        let folder = laid_out(&[("src/Maths.luau", b"return 9\n")]);
        let project = project(&folder, PROJECT);
        let mut session = session(&project, Authority::Studio);
        let sent = opened(&mut session);
        says(
            &mut session,
            json!({ "type": "hello", "protocol": wire::PROTOCOL }),
            &[],
        );
        let welcome = heard(&sent).remove(0);
        uploads(&mut session, shared_in_studio());
        session
            .files
            .write(&session.core.tree, session.core.journal.revision());
        let left_at = session.core.journal.revision();
        session.studio(Event::Closed { client: WINDOW });

        let saved = folder.path().canonicalize().unwrap().join("src/Maths.luau");
        fs::write(&saved, "return 10\n").unwrap();
        session.files_changed(&[saved]);
        let (outbox, sent) = mpsc::channel();
        let reopened = WINDOW + 1;
        session.studio(Event::Opened {
            client: reopened,
            outbox,
        });
        let hello = json!({
            "type": "hello", "protocol": wire::PROTOCOL,
            "resume": { "session": welcome.header["session"], "revision": left_at }
        });
        for header in [hello, json!({ "type": "ready" })] {
            session.studio(Event::Message {
                client: reopened,
                bytes: wire::encoded(&header, &[]),
            });
        }

        let heard = heard(&sent);
        let kinds: Vec<&Value> = heard.iter().map(|heard| &heard.header["type"]).collect();
        assert_eq!(kinds, ["welcome", "patch", "joined"]);
        let maths = named(&session.core.tree, &format!("{SHARED}.Maths"));
        assert_eq!(
            heard[1].header["updated"],
            json!([{ "id": maths, "source": "return 10\n" }])
        );
        assert!(session.clients[&reopened].is_live());
    }

    #[test]
    fn stopping_writes_what_studio_changed_before_its_wait_is_over() {
        let folder = laid_out(&[("src/Maths.luau", b"return 9\n")]);
        let project = project(&folder, PROJECT);
        let mut session = session(&project, Authority::Studio);
        let sent = opened(&mut session);
        says(
            &mut session,
            json!({ "type": "hello", "protocol": wire::PROTOCOL }),
            &[],
        );
        uploads(&mut session, shared_in_studio());
        session
            .files
            .write(&session.core.tree, session.core.journal.revision());
        heard(&sent);
        let brick = named(&session.core.tree, &format!("{SHARED}.Brick"));
        let file = folder.path().join("src/Brick.model.json");
        let anchored = || {
            let written = read_back(&file);
            written.root().properties.get(&"Anchored".into()).cloned()
        };
        let before = anchored();

        let copy = WeakDom::new(
            InstanceBuilder::new("Part")
                .with_name("Brick")
                .with_property("Anchored", true),
        );
        let base = session.core.journal.revision();
        let payload = binary::write(&copy, &[copy.root_ref()], Packing::Plain).unwrap();
        says(
            &mut session,
            json!({
                "type": "change", "base": base, "seq": 1,
                "updated": [{ "id": brick, "carrier": 0 }],
                "delivery": { "count": 1, "segments": [payload.len()], "pieces": [{ "at": 0 }] }
            }),
            &payload,
        );
        session.write_what_is_due();
        let while_waiting = anchored();
        session.write_what_is_waiting();

        assert_eq!(while_waiting, before);
        assert_eq!(anchored(), Some(Variant::Bool(true)));
        assert!(session.files.next_write().is_none());
    }

    #[test]
    fn a_studio_change_that_loses_to_the_files_is_put_back_and_explained() {
        let folder = laid_out(&[("src/Maths.luau", b"return 9\n")]);
        let project = project(&folder, PROJECT);
        let mut session = session(&project, Authority::Files);
        let sent = opened(&mut session);
        says(
            &mut session,
            json!({ "type": "hello", "protocol": wire::PROTOCOL }),
            &[],
        );
        uploads(&mut session, shared_in_studio());
        heard(&sent);
        let maths = named(&session.core.tree, &format!("{SHARED}.Maths"));
        let base = session.core.journal.revision();
        let saved = folder.path().canonicalize().unwrap().join("src/Maths.luau");
        fs::write(&saved, "return 10\n").unwrap();
        session.files_changed(&[saved]);
        heard(&sent);

        let copy = WeakDom::new(
            InstanceBuilder::new("ModuleScript")
                .with_name("Maths")
                .with_property("Source", "return 11\n"),
        );
        let payload = binary::write(&copy, &[copy.root_ref()], Packing::Plain).unwrap();
        says(
            &mut session,
            json!({
                "type": "change", "base": base, "seq": 1,
                "updated": [{ "id": maths, "carrier": 0 }],
                "delivery": { "count": 1, "segments": [payload.len()], "pieces": [{ "at": 0 }] }
            }),
            &payload,
        );

        let notices: Vec<String> = heard(&sent)
            .into_iter()
            .filter(|heard| heard.header["type"] == "notice")
            .map(|heard| heard.header["text"].as_str().unwrap().to_string())
            .collect();
        assert_eq!(notices.len(), 1);
        assert!(notices[0].starts_with(&format!("Studio's change to {SHARED}.Maths.Source")));
    }

    #[test]
    fn what_studio_may_not_change_is_put_back_and_explained() {
        let folder = laid_out(&[("src/Maths.luau", b"return 9\n")]);
        let project = project(&folder, PROJECT);
        let mut session = session(&project, Authority::Studio);
        let sent = opened(&mut session);
        says(
            &mut session,
            json!({ "type": "hello", "protocol": wire::PROTOCOL }),
            &[],
        );
        uploads(&mut session, shared_in_studio());
        heard(&sent);
        let shared = named(&session.core.tree, SHARED);

        let base = session.core.journal.revision();
        says(
            &mut session,
            json!({ "type": "change", "base": base, "seq": 1, "removed": [shared] }),
            &[],
        );

        let answers = heard(&sent);
        let kinds: Vec<&str> = answers
            .iter()
            .map(|heard| heard.header["type"].as_str().unwrap())
            .collect();
        assert_eq!(kinds, ["patch", "settled", "notice"]);
        assert_eq!(answers[0].header["ids"][0], shared);
        assert!(session.core.tree.holds(shared));
    }
}
