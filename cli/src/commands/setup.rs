//! `tether setup`: lets git compare and merge model files through tether. It names tether's diff
//! and merge drivers for `*.rbxm` in the repository's `.gitattributes`, and defines them in the
//! repository's own git config, which git does not share, so each clone runs it once.

use std::fs;
use std::path::PathBuf;
use std::process::Command;

const PATTERN: &str = "*.rbxm";
const DRIVER: &str = "tether";
const ATTRIBUTES_FILE: &str = ".gitattributes";

/// Sets git up to diff and merge the repository's model files with tether.
pub fn setup() -> Result<(), String> {
    let root = PathBuf::from(git(&["rev-parse", "--show-toplevel"])?.trim());
    let file = root.join(ATTRIBUTES_FILE);
    let existing = fs::read_to_string(&file).unwrap_or_default();
    let attributes = with_drivers(&existing);
    if attributes != existing {
        fs::write(&file, &attributes).map_err(|error| format!("{}: {error}", file.display()))?;
        println!(
            "{} names tether's diff and merge for {PATTERN}.",
            file.display()
        );
    }
    for (key, value) in config() {
        git(&["config", "--local", &key, value])?;
    }
    println!(
        "This repository's git config defines them. Commit {ATTRIBUTES_FILE} so every clone uses them, and run `tether setup` once in each clone."
    );
    Ok(())
}

/// The `.gitattributes` text with `diff` and `merge` set to tether on each `*.rbxm` line, or a
/// line added for it. Its other attributes, such as Git LFS's filter, stay.
fn with_drivers(existing: &str) -> String {
    let ending = if existing.contains("\r\n") {
        "\r\n"
    } else {
        "\n"
    };
    let mut found = false;
    let mut lines: Vec<String> = Vec::new();
    for line in existing.lines() {
        let mut words: Vec<&str> = line.split_whitespace().collect();
        if words.first() != Some(&PATTERN) {
            lines.push(line.to_string());
            continue;
        }
        found = true;
        words.retain(|word| !word.starts_with("diff") && !word.starts_with("merge"));
        let diff = format!("diff={DRIVER}");
        let merge = format!("merge={DRIVER}");
        words.insert(1, &merge);
        words.insert(1, &diff);
        lines.push(words.join(" "));
    }
    if !found {
        lines.push(format!("{PATTERN} diff={DRIVER} merge={DRIVER} -text"));
    }
    let mut text = lines.join(ending);
    text.push_str(ending);
    text
}

/// The git config that defines tether's drivers. `tether merge` takes model files out of Git
/// LFS itself, rather than through `git lfs merge-driver`, which hides what it prints.
fn config() -> [(String, &'static str); 4] {
    [
        (format!("diff.{DRIVER}.textconv"), "tether diff"),
        (format!("diff.{DRIVER}.cachetextconv"), "true"),
        (
            format!("merge.{DRIVER}.name"),
            "tether's merge of Roblox model files",
        ),
        (format!("merge.{DRIVER}.driver"), "tether merge %O %A %B"),
    ]
}

/// Runs git, giving what it printed, or what went wrong.
fn git(arguments: &[&str]) -> Result<String, String> {
    let output = Command::new("git")
        .args(arguments)
        .output()
        .map_err(|error| format!("git could not be run: {error}"))?;
    if !output.status.success() {
        return Err(format!(
            "`git {}` failed: {}",
            arguments.join(" "),
            String::from_utf8_lossy(&output.stderr).trim()
        ));
    }
    Ok(String::from_utf8_lossy(&output.stdout).into_owned())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_model_files_line_takes_tethers_drivers_and_keeps_the_rest() {
        let attributes = with_drivers(
            "# Auto detect\r\n* text=auto\r\n*.rbxm filter=lfs diff=lfs merge=lfs -text\r\n",
        );

        assert_eq!(
            attributes,
            "# Auto detect\r\n* text=auto\r\n*.rbxm diff=tether merge=tether filter=lfs -text\r\n"
        );
        assert_eq!(with_drivers(&attributes), attributes);
    }

    #[test]
    fn a_line_is_added_when_none_names_model_files() {
        assert_eq!(
            with_drivers("* text=auto\n"),
            "* text=auto\n*.rbxm diff=tether merge=tether -text\n"
        );
    }
}
