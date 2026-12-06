use crate::commands::{Build, Plugin, Sourcemap};
use crate::project::DEFAULT_FILE;
use std::path::PathBuf;

pub const HELP: &str = "\
tether keeps a Roblox project's files and a Studio place in step.

Usage:
  tether build     [--project FILE] --output FILE [--strict]
  tether sourcemap [--project FILE] [--output FILE]
  tether plugin    install | uninstall
  tether help

Options:
  --project FILE    The project file, or a folder holding default.project.json.
                    Defaults to default.project.json in the current folder.
  --output FILE     Where to write. `sourcemap` prints when it is left out.
  --strict          `build` fails when a model file was not fully read.
";

pub enum Command {
    Build(Build),
    Sourcemap(Sourcemap),
    Plugin(Plugin),
    Help,
    Version,
}

#[derive(Default)]
struct Given {
    project: Option<PathBuf>,
    output: Option<PathBuf>,
    strict: bool,
}

pub fn parse(arguments: &[String]) -> Result<Command, String> {
    let Some((command, rest)) = arguments.split_first() else {
        return Ok(Command::Help);
    };
    let allowed: &[&str] = match command.as_str() {
        "help" | "--help" | "-h" => return Ok(Command::Help),
        "version" | "--version" | "-V" => return Ok(Command::Version),
        "plugin" => {
            return match rest {
                [action] if action == "install" => Ok(Command::Plugin(Plugin::Install)),
                [action] if action == "uninstall" => Ok(Command::Plugin(Plugin::Uninstall)),
                _ => Err("`tether plugin` takes `install` or `uninstall`".to_string()),
            };
        }
        "build" => &["--project", "--output", "--strict"],
        "sourcemap" => &["--project", "--output"],
        other => return Err(format!("`{other}` is not a tether command")),
    };

    let mut given = Given::default();
    let mut rest = rest.iter();
    while let Some(option) = rest.next() {
        if !allowed.contains(&option.as_str()) {
            return Err(format!("`{option}` is not an option of `tether {command}`"));
        }
        let mut value = || {
            rest.next()
                .cloned()
                .ok_or_else(|| format!("`{option}` needs a value"))
        };
        match option.as_str() {
            "--project" => given.project = Some(value()?.into()),
            "--output" => given.output = Some(value()?.into()),
            "--strict" => given.strict = true,
            _ => {}
        }
    }

    let project = given.project.unwrap_or_else(|| DEFAULT_FILE.into());
    Ok(match command.as_str() {
        "build" => Command::Build(Build {
            project,
            output: given.output.ok_or("`tether build` needs --output FILE")?,
            strict: given.strict,
        }),
        _ => Command::Sourcemap(Sourcemap {
            project,
            output: given.output,
        }),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn parsed(words: &[&str]) -> Result<Command, String> {
        parse(
            &words
                .iter()
                .map(|word| word.to_string())
                .collect::<Vec<_>>(),
        )
    }

    #[test]
    fn build_reads_its_options_in_any_order() {
        let Ok(Command::Build(build)) = parsed(&[
            "build",
            "--strict",
            "--output",
            "out.rbxl",
            "--project",
            "game",
        ]) else {
            panic!("not a build");
        };

        assert_eq!(build.project, PathBuf::from("game"));
        assert_eq!(build.output, PathBuf::from("out.rbxl"));
        assert!(build.strict);
    }

    #[test]
    fn the_project_defaults_to_the_one_in_the_current_folder() {
        let Ok(Command::Sourcemap(sourcemap)) = parsed(&["sourcemap"]) else {
            panic!("not a sourcemap");
        };

        assert_eq!(sourcemap.project, PathBuf::from("default.project.json"));
        assert_eq!(sourcemap.output, None);
    }

    #[test]
    fn mistakes_are_named() {
        let refusal = |words: &[&str]| parsed(words).err().unwrap();

        assert_eq!(refusal(&["biuld"]), "`biuld` is not a tether command");
        assert_eq!(refusal(&["build"]), "`tether build` needs --output FILE");
        assert_eq!(refusal(&["build", "--output"]), "`--output` needs a value");
        assert_eq!(
            refusal(&["sourcemap", "--strict"]),
            "`--strict` is not an option of `tether sourcemap`"
        );
    }

    #[test]
    fn the_plugin_command_takes_one_action() {
        assert!(matches!(
            parsed(&["plugin", "install"]),
            Ok(Command::Plugin(Plugin::Install))
        ));
        assert!(matches!(
            parsed(&["plugin", "uninstall"]),
            Ok(Command::Plugin(Plugin::Uninstall))
        ));
        assert_eq!(
            parsed(&["plugin"]).err().unwrap(),
            "`tether plugin` takes `install` or `uninstall`"
        );
    }

    #[test]
    fn nothing_at_all_asks_for_help() {
        assert!(matches!(parsed(&[]), Ok(Command::Help)));
    }
}
