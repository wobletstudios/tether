#[path = "src/plugin/pack.rs"]
mod pack;

use std::env;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::ExitCode;

const PLUGIN_SOURCES: &str = "../plugin";
const PACKED_FILE_NAME: &str = "Tether.rbxm";

fn main() -> ExitCode {
    println!("cargo:rerun-if-changed={PLUGIN_SOURCES}");
    println!("cargo:rerun-if-changed=build.rs");
    match write_packed_plugin() {
        Ok(()) => ExitCode::SUCCESS,
        Err(problem) => {
            eprintln!("couldn't pack the Studio plugin: {problem}");
            ExitCode::FAILURE
        }
    }
}

fn write_packed_plugin() -> Result<(), String> {
    let packed = pack::packed(Path::new(PLUGIN_SOURCES))?;
    let out_folder = env::var_os("OUT_DIR").ok_or("OUT_DIR isn't set")?;
    let file = PathBuf::from(out_folder).join(PACKED_FILE_NAME);
    fs::write(&file, packed).map_err(|error| format!("{}: {error}", file.display()))
}
