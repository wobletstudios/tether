pub mod diff;
pub mod merge;
pub mod serve;
pub mod setup;
pub mod trace;
pub mod unpack;

use crate::core::journal::Origin;
use crate::core::{Authority, Core};
use crate::files::Files;
use crate::files::write::AtStake;
use crate::project::Project;
use crate::{place, plugin, sourcemap, studio};
use std::fs;
use std::io::{IsTerminal, Write};
use std::path::{Path, PathBuf};

const MOST_PATHS_LISTED: usize = 12;

pub struct Build {
    pub project: PathBuf,
    pub output: PathBuf,
    pub strict: bool,
}

pub struct Sourcemap {
    pub project: PathBuf,
    pub output: Option<PathBuf>,
    pub listed: sourcemap::Listed,
}

pub enum Plugin {
    Install,
    WriteTo(PathBuf),
    Uninstall,
}

pub fn build(arguments: &Build) -> Result<(), String> {
    let project = loaded(&arguments.project)?;
    let read = read(&project, Authority::Files)?;

    let is_incomplete = warn_of_what_was_lost(&project, &read.files);
    if is_incomplete && arguments.strict {
        return Err("some model files were not fully read, and --strict was given".to_string());
    }

    let expected = place::ending(&read.core.tree);
    let given = arguments
        .output
        .extension()
        .and_then(|ending| ending.to_str());
    if given != Some(expected) {
        return Err(format!(
            "this project builds a .{expected} file; give --output a name ending in .{expected}"
        ));
    }
    let bytes = place::built(&read.core.tree)?;
    written(&arguments.output, &bytes)?;
    println!("Built {}", arguments.output.display());
    Ok(())
}

pub fn sourcemap(arguments: &Sourcemap) -> Result<(), String> {
    let project = loaded(&arguments.project)?;
    let read = read(&project, Authority::Files)?;
    let text = sourcemap::written(
        &read.core.tree,
        &project.folder,
        &|id| read.files.paths(id),
        arguments.listed,
    )
    .text;
    match &arguments.output {
        Some(output) => written(output, text.as_bytes()),
        None => {
            println!("{text}");
            Ok(())
        }
    }
}

pub fn plugin(action: &Plugin) -> Result<(), String> {
    match action {
        Plugin::WriteTo(file) => {
            plugin::written(file)?;
            println!("Wrote the Studio plugin to {}.", file.display());
        }
        Plugin::Install => {
            let installed = plugin::install(&studio::plugins_folder()?)?;
            println!(
                "Installed the Studio plugin at {}. Restart Studio to load it.",
                installed.display()
            );
        }
        Plugin::Uninstall => match plugin::uninstall(&studio::plugins_folder()?)? {
            Some(removed) => println!("Removed {}.", removed.display()),
            None => println!("The Studio plugin was not installed."),
        },
    }
    Ok(())
}

struct Read<'a> {
    core: Core,
    files: Files<'a>,
}

fn loaded(path: &Path) -> Result<Project, String> {
    let project = Project::load(path)?;
    for warning in &project.warnings {
        eprintln!("warning: {}: {warning}", project.file.display());
    }
    Ok(project)
}

fn warn_of_what_was_lost(project: &Project, files: &Files) -> bool {
    for (path, lost) in &files.lost {
        eprintln!("warning: {}: {}", shown(project, path), lost.says());
    }
    let is_incomplete = !files.lost.is_empty();
    if is_incomplete {
        eprintln!(
            "warning: the properties above were not read, because this tether is older than the Studio that saved them. Update tether."
        );
    }
    is_incomplete
}

fn read(project: &Project, authority: Authority) -> Result<Read<'_>, String> {
    let mut files = Files::new(project);
    let mut core = Core::new(authority);
    let mut change = files.first()?;
    let accepted = core.accept(
        Origin::Files,
        change.base,
        change.patch,
        &mut change.fragment,
    );
    files.settled(
        &core.tree,
        change.arriving,
        &accepted.applied,
        core.journal.revision(),
    );
    Ok(Read { core, files })
}

fn agrees_to(project: &Project, at_stake: &AtStake, why: &str, otherwise: &str) -> bool {
    if at_stake.deleted.is_empty() && at_stake.overwritten.is_empty() {
        return true;
    }
    println!("{why}");
    list(
        project,
        "Not in the place, so these files will be deleted:",
        &at_stake.deleted,
    );
    list(
        project,
        "Different in the place, so these model files will be overwritten:",
        &at_stake.overwritten,
    );
    if !std::io::stdin().is_terminal() {
        println!("Not going ahead, because nobody can be asked here. {otherwise}");
        return false;
    }
    print!("Go ahead? [y/N] ");
    let _ = std::io::stdout().flush();
    let mut answer = String::new();
    let _ = std::io::stdin().read_line(&mut answer);
    matches!(answer.trim().to_ascii_lowercase().as_str(), "y" | "yes")
}

fn list(project: &Project, heading: &str, paths: &[PathBuf]) {
    if paths.is_empty() {
        return;
    }
    println!("{heading}");
    for path in paths.iter().take(MOST_PATHS_LISTED) {
        println!("  {}", shown(project, path));
    }
    if paths.len() > MOST_PATHS_LISTED {
        println!("  and {} more", paths.len() - MOST_PATHS_LISTED);
    }
}

fn shown(project: &Project, path: &Path) -> String {
    path.strip_prefix(&project.folder)
        .unwrap_or(path)
        .display()
        .to_string()
}

fn written(path: &Path, bytes: &[u8]) -> Result<(), String> {
    if let Some(folder) = path
        .parent()
        .filter(|folder| !folder.as_os_str().is_empty())
    {
        fs::create_dir_all(folder).map_err(|error| format!("{}: {error}", folder.display()))?;
    }
    fs::write(path, bytes).map_err(|error| format!("{}: {error}", path.display()))
}
