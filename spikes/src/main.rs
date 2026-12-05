mod chunks;
mod generate;

use std::env;
use std::process::ExitCode;

const HELP: &str = "\
Checks the engine behaviour tether depends on

Usage: harness <command>

Commands:
  generate <file> [--compression lz4|zstd|none] <Class=count>...
                                     Write a .rbxm or .rbxl holding that many instances of each class,
                                     as children of one folder named Generated
  chunks <file>                      List the chunks of a .rbxm or .rbxl: size stored, size unpacked,
                                     compression, and the class or property each one holds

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
        "-h" | "--help" => {
            print!("{HELP}");
            Ok(())
        }
        other => Err(format!("unknown command `{other}`; see harness --help")),
    }
}
