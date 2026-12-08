//! `tether merge`: merges two versions of a model file that changed apart, instance by instance
//! and property by property, for git to use as a merge driver. The ancestor becomes a tree, each
//! side is compared with it, and both differences are accepted as two origins of one journal, so
//! a change of theirs to anything ours also changed since the ancestor is rejected: a conflict.

use crate::binary::{self, Packing};
use crate::core::compare;
use crate::core::journal::Origin;
use crate::core::tree::{Added, Fragment, HOLDER, Patch, Tree};
use crate::core::{Authority, Core, Rejected};
use rbx_dom_weak::types::Ref;
use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

const THEIRS: Origin = Origin::Client(0);
const LFS_POINTER: &[u8] = b"version https://git-lfs.github.com/spec/v1";

pub struct Merge {
    pub ancestor: PathBuf,
    pub ours: PathBuf,
    pub theirs: PathBuf,
    pub output: PathBuf,
}

struct Side {
    fragment: Fragment,
    root: Ref,
}

struct Merged {
    bytes: Vec<u8>,
    conflicts: Vec<String>,
}

/// Writes the merge of both sides to the output, as a Git LFS pointer when ours is one. Where
/// both changed the same thing, ours is kept and the merge fails naming each conflict, so that
/// git marks the file as conflicted. A merge tether cannot make leaves ours as it is.
pub fn merge(arguments: &Merge) -> Result<(), String> {
    let output = arguments.output.display();
    let ours = fs::read(&arguments.ours).map_err(|error| format!("ours: {error}"))?;
    let in_lfs = ours.starts_with(LFS_POINTER);
    let merged = (|| {
        merged(
            side("the ancestor", &arguments.ancestor)?,
            side("ours", &arguments.ours)?,
            side("theirs", &arguments.theirs)?,
        )
    })();
    let merged = match merged {
        Ok(merged) => merged,
        Err(problem) => {
            fs::write(&arguments.output, &ours).map_err(|error| format!("{output}: {error}"))?;
            return Err(format!("{problem}; the file is left as ours"));
        }
    };
    let bytes = if in_lfs {
        lfs("clean", &merged.bytes)?
    } else {
        merged.bytes
    };
    fs::write(&arguments.output, bytes).map_err(|error| format!("{output}: {error}"))?;
    if merged.conflicts.is_empty() {
        return Ok(());
    }
    Err(format!(
        "both sides changed these, so ours was kept:\n  {}",
        merged.conflicts.join("\n  ")
    ))
}

/// One version of the model file, taken out of Git LFS when git gives its pointer. It is refused
/// when tether cannot read all of it, since writing the merge would drop what it could not read.
fn side(role: &str, file: &Path) -> Result<Side, String> {
    let at = |problem: String| format!("{role}: {problem}");
    let mut bytes = fs::read(file).map_err(|error| at(error.to_string()))?;
    if bytes.starts_with(LFS_POINTER) {
        bytes = lfs("smudge", &bytes).map_err(at)?;
    }
    if bytes.is_empty() {
        return Err(at(
            "is empty, as when both sides added the file; merge it by hand".to_string(),
        ));
    }
    let read = binary::read(&bytes).map_err(at)?;
    if let Some(lost) = read.lost.first() {
        return Err(at(lost.says()));
    }
    let fragment = binary::fragment(read);
    let &[root] = fragment.roots().as_slice() else {
        return Err(at(format!(
            "holds {} top-level instances; tether merges a model file holding one",
            fragment.roots().len()
        )));
    };
    Ok(Side { fragment, root })
}

/// Runs `git lfs smudge`, which turns a pointer into the file it points at, or `git lfs clean`,
/// which stores a file and gives its pointer.
fn lfs(command: &str, input: &[u8]) -> Result<Vec<u8>, String> {
    let mut child = Command::new("git")
        .args(["lfs", command])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|error| format!("`git lfs {command}` could not be run: {error}"))?;
    let mut stdin = child.stdin.take().ok_or("git lfs took no input")?;
    let input = input.to_vec();
    let feeding = std::thread::spawn(move || stdin.write_all(&input));
    let output = child
        .wait_with_output()
        .map_err(|error| format!("`git lfs {command}`: {error}"))?;
    let fed = feeding.join().map_err(|_| "git lfs's input broke off")?;
    if !output.status.success() {
        return Err(format!(
            "`git lfs {command}` failed: {}",
            String::from_utf8_lossy(&output.stderr).trim()
        ));
    }
    fed.map_err(|error| format!("`git lfs {command}`: {error}"))?;
    Ok(output.stdout)
}

/// Both sides' changes since the ancestor applied to it, ours first, with each change of theirs
/// that ours overrode named as a conflict.
fn merged(mut ancestor: Side, mut ours: Side, mut theirs: Side) -> Result<Merged, String> {
    let mut core = Core::new(Authority::Files);
    core.accept(
        Origin::Files,
        0,
        Patch {
            added: vec![Added {
                parent: HOLDER,
                root: ancestor.root,
            }],
            ..Patch::default()
        },
        &mut ancestor.fragment,
    );
    let root = core.tree.root().ok_or("the ancestor holds nothing")?;
    let ours_patch = compare::compare(&core.tree, root, &ours.fragment, ours.root)
        .toward_tree(&core.tree, &mut ours.fragment);
    let theirs_patch = compare::compare(&core.tree, root, &theirs.fragment, theirs.root)
        .toward_tree(&core.tree, &mut theirs.fragment);

    let base = core.journal.revision();
    core.accept(Origin::Files, base, ours_patch, &mut ours.fragment);
    let accepted = core.accept(THEIRS, base, theirs_patch, &mut theirs.fragment);
    let conflicts = accepted
        .rejected
        .iter()
        .map(|rejected| conflict(&core.tree, rejected))
        .collect();

    let root = core
        .tree
        .root()
        .and_then(|root| core.tree.referent(root))
        .ok_or("the merge holds nothing")?;
    Ok(Merged {
        bytes: binary::write(core.tree.dom(), &[root], Packing::Compressed)?,
        conflicts,
    })
}

/// A change of theirs that ours overrode, named for a person resolving it.
fn conflict(tree: &Tree, rejected: &Rejected) -> String {
    match rejected {
        Rejected::Set { id, property } => format!("{}.{property}", tree.path(*id)),
        Rejected::Rename { id } => format!("the name of {}", tree.path(*id)),
        Rejected::Removal { id } => format!("{}, which theirs removed", tree.path(*id)),
        Rejected::Move { id } => format!("where {} is", tree.path(*id)),
        Rejected::Addition { name, .. } => format!("{name}, which theirs added"),
        Rejected::Missing { id } => format!("{}, which ours removed", tree.path(*id)),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use rbx_dom_weak::types::Variant;
    use rbx_dom_weak::{InstanceBuilder, WeakDom};

    fn car(wheel: f32, door: f32) -> Side {
        let dom = WeakDom::new(
            InstanceBuilder::new("Folder").with_child(
                InstanceBuilder::new("Model")
                    .with_name("Car")
                    .with_child(
                        InstanceBuilder::new("Part")
                            .with_name("Wheel")
                            .with_property("Transparency", wheel),
                    )
                    .with_child(
                        InstanceBuilder::new("Part")
                            .with_name("Door")
                            .with_property("Transparency", door),
                    ),
            ),
        );
        let roots = dom.root().children().to_vec();
        let bytes = binary::write(&dom, &roots, Packing::Plain).unwrap();
        let fragment = binary::fragment(binary::read(&bytes).unwrap());
        let root = fragment.roots()[0];
        Side { fragment, root }
    }

    fn transparency(bytes: &[u8], part: &str) -> Variant {
        let dom = binary::read(bytes).unwrap().dom;
        let car = dom.get_by_ref(dom.root().children()[0]).unwrap();
        let part = car
            .children()
            .iter()
            .map(|&child| dom.get_by_ref(child).unwrap())
            .find(|child| child.name == part)
            .unwrap();
        part.properties[&"Transparency".into()].clone()
    }

    #[test]
    fn changes_to_different_properties_are_both_kept() {
        let merged = merged(car(0.0, 0.0), car(0.5, 0.0), car(0.0, 0.25)).unwrap();

        assert_eq!(merged.conflicts, Vec::<String>::new());
        assert_eq!(transparency(&merged.bytes, "Wheel"), Variant::Float32(0.5));
        assert_eq!(transparency(&merged.bytes, "Door"), Variant::Float32(0.25));
    }

    #[test]
    fn a_property_both_sides_changed_keeps_ours_and_is_a_conflict() {
        let merged = merged(car(0.0, 0.0), car(0.5, 0.0), car(0.75, 0.25)).unwrap();

        assert_eq!(merged.conflicts, ["Car.Wheel.Transparency"]);
        assert_eq!(transparency(&merged.bytes, "Wheel"), Variant::Float32(0.5));
        assert_eq!(transparency(&merged.bytes, "Door"), Variant::Float32(0.25));
    }
}
