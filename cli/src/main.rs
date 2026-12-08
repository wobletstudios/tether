mod arguments;
mod binary;
mod commands;
mod core;
mod files;
mod place;
mod plugin;
mod project;
mod reflection;
mod server;
mod sourcemap;
mod studio;
mod wire;

use arguments::Command;
use std::process::ExitCode;

fn main() -> ExitCode {
    let arguments: Vec<String> = std::env::args().skip(1).collect();
    let done = match arguments::parse(&arguments) {
        Ok(Command::Help) => {
            print!("{}", arguments::HELP);
            Ok(())
        }
        Ok(Command::Version) => {
            println!("tether {}", env!("CARGO_PKG_VERSION"));
            Ok(())
        }
        Ok(Command::Serve(serve)) => commands::serve::serve(&serve),
        Ok(Command::KeepSourcemap(watched)) => commands::serve::keep_a_sourcemap(&watched),
        Ok(Command::Plugin(action)) => commands::plugin(&action),
        Ok(Command::Build(build)) => commands::build(&build),
        Ok(Command::Sourcemap(sourcemap)) => commands::sourcemap(&sourcemap),
        Ok(Command::Unpack(unpack)) => commands::unpack::unpack(&unpack),
        Ok(Command::Diff(file)) => commands::diff::diff(&file),
        Ok(Command::Merge(merge)) => commands::merge::merge(&merge),
        Ok(Command::Setup) => commands::setup::setup(),
        Err(problem) => Err(format!("{problem}\n\n{}", arguments::HELP)),
    };
    match done {
        Ok(()) => ExitCode::SUCCESS,
        Err(problem) => {
            eprintln!("error: {problem}");
            ExitCode::FAILURE
        }
    }
}
