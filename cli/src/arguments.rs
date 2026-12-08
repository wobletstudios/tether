use crate::commands::merge::Merge;
use crate::commands::serve::{Serve, Watched};
use crate::commands::unpack::Unpack;
use crate::commands::{Build, Plugin, Sourcemap};
use crate::core::Authority;
use crate::project::DEFAULT_FILE;
use crate::server::client::Mode;
use crate::sourcemap::Listed;
use std::path::PathBuf;

pub const HELP: &str = "\
tether keeps a Roblox project's files and a Studio place in step.

Usage:
  tether serve     [--project FILE] [--mode MODE] [--auth SIDE] [--open]
                   [--sourcemap FILE] [--include-non-scripts] [--yes]
                   [--until-stdin-closes]
  tether build     [--project FILE] --output FILE [--strict]
  tether unpack    [--project FILE] --input FILE [--yes] [--services-only]
                   [--exact]
  tether sourcemap [--project FILE] [--output FILE] [--watch]
                   [--include-non-scripts]
  tether plugin    install [--output FILE] | uninstall
  tether diff      FILE
  tether merge     ANCESTOR OURS THEIRS [--output FILE]
  tether setup
  tether help

For git:
  diff              Prints a model file as text, for git's textconv.
  merge             Merges two versions of a model file with the version they
                    share, instance by instance and property by property, for a
                    git merge driver. Where both changed the same thing, OURS
                    is kept and the merge fails, naming each conflict.
  setup             Names tether's diff and merge for *.rbxm in .gitattributes,
                    and defines them in this clone's git config.

Options:
  --project FILE    The project file, or a folder holding default.project.json.
                    Defaults to default.project.json in the current folder.
  --mode MODE       two-way (default), files (files to Studio only) or
                    studio (Studio to files only).
  --auth SIDE       Which side wins when both changed the same thing, and wins
                    the first sync: studio (default) or files.
  --open            `serve` builds the place and opens it in Studio.
  --sourcemap FILE  `serve` keeps a sourcemap at FILE up to date.
  --include-non-scripts
                    The sourcemap lists every instance, not only scripts and
                    the instances that hold them.
  --yes             `serve` and `unpack` do not ask before deleting files or
                    overwriting model files.
  --until-stdin-closes
                    `serve` stops, after writing what is waiting, once its
                    input closes, as when the program that started it exits.
                    Needs --yes.
  --input FILE      The place `unpack` writes into the project's files.
  --services-only   `unpack` writes only the properties and attributes of the
                    services, and leaves every other file as it is.
  --exact           `unpack` gives each instance exactly the properties the
                    place holds: one the files lack is written, one the place
                    lacks is removed. Unpack a place Studio saved to bring the
                    files up to what the engine saves.
  --output FILE     Where to write. `sourcemap` prints when it is left out;
                    `plugin install` writes there instead of Studio's plugins
                    folder; `merge` writes there instead of over OURS.
  --watch           `sourcemap` keeps --output up to date until stopped.
  --strict          `build` fails when a model file was not fully read.
";

pub enum Command {
    Serve(Serve),
    Build(Build),
    Unpack(Unpack),
    Sourcemap(Sourcemap),
    KeepSourcemap(Watched),
    Plugin(Plugin),
    Diff(PathBuf),
    Merge(Merge),
    Setup,
    Help,
    Version,
}

#[derive(Default)]
struct Given {
    project: Option<PathBuf>,
    input: Option<PathBuf>,
    output: Option<PathBuf>,
    sourcemap: Option<PathBuf>,
    mode: Option<String>,
    authority: Option<String>,
    strict: bool,
    open: bool,
    yes: bool,
    watch: bool,
    include_non_scripts: bool,
    until_stdin_closes: bool,
    services_only: bool,
    exact: bool,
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
                [action, option, file] if action == "install" && option == "--output" => {
                    Ok(Command::Plugin(Plugin::WriteTo(file.into())))
                }
                [action] if action == "uninstall" => Ok(Command::Plugin(Plugin::Uninstall)),
                _ => Err(
                    "`tether plugin` takes `install [--output FILE]` or `uninstall`".to_string(),
                ),
            };
        }
        "diff" => {
            return match rest {
                [file] => Ok(Command::Diff(file.into())),
                _ => Err("`tether diff` takes one model file".to_string()),
            };
        }
        "merge" => {
            let (files, output) = match rest {
                [files @ .., option, output] if option == "--output" => (files, Some(output)),
                files => (files, None),
            };
            return match files {
                [ancestor, ours, theirs] => Ok(Command::Merge(Merge {
                    ancestor: ancestor.into(),
                    ours: ours.into(),
                    theirs: theirs.into(),
                    output: output.unwrap_or(ours).into(),
                })),
                _ => Err(
                    "`tether merge` takes ANCESTOR OURS THEIRS and optionally --output FILE"
                        .to_string(),
                ),
            };
        }
        "setup" => {
            return match rest {
                [] => Ok(Command::Setup),
                _ => Err("`tether setup` takes no options".to_string()),
            };
        }
        "serve" => &[
            "--project",
            "--mode",
            "--auth",
            "--open",
            "--sourcemap",
            "--include-non-scripts",
            "--yes",
            "--until-stdin-closes",
        ],
        "build" => &["--project", "--output", "--strict"],
        "unpack" => &[
            "--project",
            "--input",
            "--yes",
            "--services-only",
            "--exact",
        ],
        "sourcemap" => &["--project", "--output", "--watch", "--include-non-scripts"],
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
            "--input" => given.input = Some(value()?.into()),
            "--output" => given.output = Some(value()?.into()),
            "--sourcemap" => given.sourcemap = Some(value()?.into()),
            "--mode" => given.mode = Some(value()?),
            "--auth" => given.authority = Some(value()?),
            "--strict" => given.strict = true,
            "--open" => given.open = true,
            "--yes" => given.yes = true,
            "--services-only" => given.services_only = true,
            "--exact" => given.exact = true,
            "--watch" => given.watch = true,
            "--include-non-scripts" => given.include_non_scripts = true,
            "--until-stdin-closes" => given.until_stdin_closes = true,
            _ => {}
        }
    }

    if given.until_stdin_closes && !given.yes {
        return Err(
            "`--until-stdin-closes` needs `--yes`: standard input cannot answer a question while it is watched"
                .to_string(),
        );
    }
    let project = given.project.unwrap_or_else(|| DEFAULT_FILE.into());
    let listed = if given.include_non_scripts {
        Listed::Everything
    } else {
        Listed::Scripts
    };
    Ok(match command.as_str() {
        "serve" => Command::Serve(Serve {
            project,
            mode: match given.mode.as_deref() {
                None | Some("two-way") => Mode::TwoWay,
                Some("files") => Mode::Files,
                Some("studio") => Mode::Studio,
                Some(other) => {
                    return Err(format!(
                        "`--mode {other}` is not a mode; use two-way, files or studio"
                    ));
                }
            },
            authority: match given.authority.as_deref() {
                None | Some("studio") => Authority::Studio,
                Some("files") => Authority::Files,
                Some(other) => {
                    return Err(format!(
                        "`--auth {other}` is not a side; use studio or files"
                    ));
                }
            },
            open: given.open,
            sourcemap: given.sourcemap,
            listed,
            yes: given.yes,
            until_stdin_closes: given.until_stdin_closes,
        }),
        "build" => Command::Build(Build {
            project,
            output: given.output.ok_or("`tether build` needs --output FILE")?,
            strict: given.strict,
        }),
        "unpack" => Command::Unpack(Unpack {
            project,
            input: given.input.ok_or("`tether unpack` needs --input FILE")?,
            yes: given.yes,
            services_only: given.services_only,
            exact: given.exact,
        }),
        _ if given.watch => Command::KeepSourcemap(Watched {
            project,
            output: given
                .output
                .ok_or("`tether sourcemap --watch` needs --output FILE")?,
            listed,
        }),
        _ => Command::Sourcemap(Sourcemap {
            project,
            output: given.output,
            listed,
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
    fn merge_writes_over_ours_unless_given_an_output() {
        let Ok(Command::Merge(over_ours)) = parsed(&["merge", "base", "ours", "theirs"]) else {
            panic!("not a merge");
        };
        let Ok(Command::Merge(elsewhere)) =
            parsed(&["merge", "base", "ours", "theirs", "--output", "out"])
        else {
            panic!("not a merge");
        };

        assert_eq!(over_ours.output, PathBuf::from("ours"));
        assert_eq!(elsewhere.output, PathBuf::from("out"));
        assert_eq!(elsewhere.theirs, PathBuf::from("theirs"));
        assert!(parsed(&["merge", "base", "ours"]).is_err());
        assert!(matches!(
            parsed(&["diff", "Car.rbxm"]),
            Ok(Command::Diff(_))
        ));
        assert!(matches!(parsed(&["setup"]), Ok(Command::Setup)));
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
    fn serve_syncs_both_ways_and_lets_studio_win_unless_told_otherwise() {
        let Ok(Command::Serve(plain)) = parsed(&["serve"]) else {
            panic!("not a serve");
        };
        let Ok(Command::Serve(told)) = parsed(&[
            "serve",
            "--mode",
            "files",
            "--auth",
            "files",
            "--open",
            "--yes",
            "--sourcemap",
            "map.json",
            "--include-non-scripts",
            "--until-stdin-closes",
        ]) else {
            panic!("not a serve");
        };
        assert_eq!(plain.listed, Listed::Scripts);
        assert_eq!(told.listed, Listed::Everything);

        assert_eq!(plain.mode, Mode::TwoWay);
        assert_eq!(plain.authority, Authority::Studio);
        assert!(!plain.open && !plain.yes && plain.sourcemap.is_none());
        assert!(!plain.until_stdin_closes && told.until_stdin_closes);
        assert_eq!(
            parsed(&["serve", "--until-stdin-closes"]).err().unwrap(),
            "`--until-stdin-closes` needs `--yes`: standard input cannot answer a question while it is watched"
        );
        assert_eq!(told.mode, Mode::Files);
        assert_eq!(told.authority, Authority::Files);
        assert!(told.open && told.yes);
        assert_eq!(told.sourcemap, Some(PathBuf::from("map.json")));
        assert_eq!(
            parsed(&["serve", "--mode", "both"]).err().unwrap(),
            "`--mode both` is not a mode; use two-way, files or studio"
        );
    }

    #[test]
    fn unpack_needs_a_place_to_read() {
        let Ok(Command::Unpack(unpack)) = parsed(&["unpack", "--input", "game.rbxl", "--yes"])
        else {
            panic!("not an unpack");
        };

        assert_eq!(unpack.input, PathBuf::from("game.rbxl"));
        assert!(unpack.yes);
        assert_eq!(
            parsed(&["unpack"]).err().unwrap(),
            "`tether unpack` needs --input FILE"
        );
    }

    #[test]
    fn unpack_can_write_only_the_services() {
        let Ok(Command::Unpack(whole)) = parsed(&["unpack", "--input", "game.rbxl"]) else {
            panic!("not an unpack");
        };
        let Ok(Command::Unpack(services)) =
            parsed(&["unpack", "--input", "game.rbxl", "--services-only"])
        else {
            panic!("not an unpack");
        };

        assert!(!whole.services_only);
        assert!(services.services_only);
        assert!(!whole.exact);
        assert_eq!(
            parsed(&["build", "--output", "game.rbxl", "--services-only"])
                .err()
                .unwrap(),
            "`--services-only` is not an option of `tether build`"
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
        assert!(matches!(
            parsed(&["plugin", "install", "--output", "Build/Tether.rbxm"]),
            Ok(Command::Plugin(Plugin::WriteTo(file))) if file == std::path::Path::new("Build/Tether.rbxm")
        ));
        assert_eq!(
            parsed(&["plugin"]).err().unwrap(),
            "`tether plugin` takes `install [--output FILE]` or `uninstall`"
        );
    }

    #[test]
    fn a_watched_sourcemap_needs_somewhere_to_go() {
        assert!(matches!(
            parsed(&["sourcemap", "--watch", "--output", "map.json"]),
            Ok(Command::KeepSourcemap(_))
        ));
        assert_eq!(
            parsed(&["sourcemap", "--watch"]).err().unwrap(),
            "`tether sourcemap --watch` needs --output FILE"
        );
    }

    #[test]
    fn nothing_at_all_asks_for_help() {
        assert!(matches!(parsed(&[]), Ok(Command::Help)));
    }
}
