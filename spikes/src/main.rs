mod chunks;
mod generate;
mod plugin;
mod reflection;
mod report;
mod run;
mod socket;

use std::env;
use std::process::ExitCode;

const HELP: &str = "\
Checks the engine behaviour tether depends on

Usage: harness <command>

Commands:
  generate <file> <word>...          Write a .rbxm or .rbxl of generated instances. Words:
                                       Class=count     that many instances of a class, under one folder
                                       compression=K   lz4 (the default), zstd or none
                                       roots           every instance is a root, with no folder
                                       stale           each carries a property the engine never had
                                       retyped         Anchored is written as a string
                                       mesh            each MeshPart carries a mesh id
  chunks <file>                      List the chunks of a .rbxm or .rbxl: size stored, size unpacked,
                                     compression, and the class or property each one holds
  run <experiment> [argument]...     Hand an experiment to the harness plugin in an open Studio window,
                                     serve what it asks for, and print what it found
  plugin install                     Pack the Luau in plugin/ into a model in Studio's plugins folder,
                                     replacing any copy installed before
  plugin uninstall                   Remove that model

Options:
  -h, --help                         Print this help
";

fn main() -> ExitCode {
    let arguments: Vec<String> = env::args().skip(1).collect();
    match run(&arguments) {
        Ok(()) => ExitCode::SUCCESS,
        Err(message) => {
            eprintln!("{message}");
            ExitCode::FAILURE
        }
    }
}

fn run(arguments: &[String]) -> Result<(), String> {
    let Some((command, rest)) = arguments.split_first() else {
        print!("{HELP}");
        return Ok(());
    };
    match command.as_str() {
        "generate" => generate::run(rest),
        "chunks" => chunks::run(rest),
        "run" => run::run(rest),
        "plugin" => plugin::run(rest),
        "-h" | "--help" => {
            print!("{HELP}");
            Ok(())
        }
        other => Err(format!("unknown command `{other}`; see harness --help")),
    }
}
