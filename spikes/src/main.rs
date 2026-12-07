mod chunks;
mod compare;
mod forms;
mod generate;
mod grafts;
mod launch;
mod places;
mod plugin;
mod reflection;
mod report;
mod run;
mod snapshot;
mod socket;
mod splice;
mod store;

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
                                       groups=N        the instances are shared between N models
                                       stale           each carries a property the engine never had
                                       retyped         Anchored is written as a string
                                       mesh            each MeshPart carries a mesh id
                                       rich            each part is turned, coloured and given a material
                                       old             asset ids, fonts and brick colours are written the
                                                       way an older Studio saved them
  chunks <file>                      List the chunks of a .rbxm or .rbxl: size stored, size unpacked,
                                     compression, and the class or property each one holds
  dump <file>                        Print every instance of a .rbxm or .rbxl with the properties
                                     rbx_binary reads, as JSON
  run <experiment> [argument]...     Hand an experiment to the harness plugin in an open Studio window,
                                     serve what it asks for, and print what it found
  launch [again|spliced]             Build a place holding a launch key, open it in Studio, and have the
                                     plugin there compare what the engine made of it with what was built;
                                     with again, build the place from what the engine sent back last time;
                                     with spliced, splice the model files `run splice` stored into the
                                     place and have the plugin compare each with its file
  plugin install                     Pack the Luau in plugin/ into a model in Studio's plugins folder,
                                     replacing any copy installed before
  plugin uninstall                   Remove that model
  places <first> <second>            Compare two place files instance by instance: instances only one
                                     holds, properties that differ, and children in another order
  snapshot <model> <place> <Service=count>...
                                     Assemble the services' children the snapshot experiment stored,
                                     in order, into one place, to compare with what tether builds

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
        "dump" => report::run(rest),
        "run" => run::run(rest),
        "launch" => launch::run(rest),
        "plugin" => plugin::run(rest),
        "places" => places::run(rest),
        "snapshot" => snapshot::run(rest),
        "-h" | "--help" => {
            print!("{HELP}");
            Ok(())
        }
        other => Err(format!("unknown command `{other}`; see harness --help")),
    }
}
