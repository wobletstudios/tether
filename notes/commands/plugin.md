# `tether plugin`

Puts the Studio plugin where Studio loads plugins from, or takes it away. The plugin is not downloaded or found on disk: the `plugin/` folder is packed into a `.rbxm` when the CLI is compiled and embedded in the binary, so `install` always writes the plugin that matches the CLI. `install` leaves `Tether.rbxm` in the [plugins folder](README.md#plugins-folder); `uninstall` removes it.

## In and out

- Arguments: exactly one of `install` or `uninstall`.
- Read: the environment variable `HOME` (macOS) or `LOCALAPPDATA` (Windows). Nothing else; the plugin's bytes are inside the binary.
- Written: `install` creates the plugins folder if needed and writes `<plugins folder>/Tether.rbxm`, replacing any file there. `uninstall` deletes that file.
- Ends:
  - `install`: `Installed the Studio plugin at <file>. Restart Studio to load it.` on stdout, exit code 0.
  - `uninstall`: `Removed <file>.` or `The Studio plugin was not installed.` on stdout, exit code 0.
  - Failure: `error: <problem>` on stderr, exit code 1.

## Walkthrough: compile time

This half runs when `cargo` builds the CLI, not when `tether` runs.

1. **Run the build script.** `cli/build.rs` `main` tells cargo to rerun it when `../plugin` or `build.rs` changes (`cargo:rerun-if-changed`), then calls `write_packed_plugin`. On failure it prints `couldn't pack the Studio plugin: <problem>` and exits with failure, which fails the compile.

2. **Pack the folder.** `pack::packed(Path::new("../plugin"))` (`cli/src/plugin/pack.rs`, which `build.rs` includes with `#[path]`). The path is relative to the `cli` crate, where cargo runs build scripts. `pack.rs` uses only the build-dependencies (`rbx_binary`, `rbx_dom_weak`) and none of the CLI's modules, so its rules are its own, not the file reader's.

   ```text
   packed(folder):
       root  = folder_instance(folder, name: "Tether", left_out: ["tests"])
       dom   = WeakDom with root as its root
       bytes = rbx_binary::to_writer(dom, [root])       # error "<folder>: <error>"
   ```

   ```text
   folder_instance(folder, name, left_out):
       init = first of INIT_RULES_BY_PRECEDENCE that is a file in folder:
                  1. init.server.luau -> Script
                  2. init.luau        -> ModuleScript
       instance = init ? <its class> with Source = source(init file) : Folder
       for entry in entries(folder):                  # sorted by file name
           skip when: entry is the chosen init file
                      or its name starts with "."
                      or its name is in left_out
           a folder -> child folder_instance(entry, its name, left_out: [])
           a file   -> file_instance(entry), skipped when no rule matches
       return instance named <name> with those children
   ```

   ```text
   file_instance(entry):
       first of FILE_RULES_LONGEST_ENDING_FIRST whose ending the name has:
           ".server.luau" -> Script
           ".client.luau" -> LocalScript
           ".luau"        -> ModuleScript
       name = file name without that ending
       Source = source(file)
   ```

   ```text
   source(file):
       text = read file as UTF-8                    # error "<file>: <io error>", also for invalid UTF-8
       remove a leading byte order mark (U+FEFF)
       replace every CRLF with LF
   ```

   `entries` lists the folder (error `<folder>: <io error>`), requires every name to be UTF-8 (`<path>: the name isn't valid UTF-8`), and sorts by file name as a string, so the order is byte order (`Z` before `a`) and children come out the same on every system. Packing the same folder twice gives the same bytes (the unit test `packing_twice_gives_the_same_bytes`).

3. **Store it.** `write_packed_plugin` writes the bytes to `$OUT_DIR/Tether.rbxm` (`OUT_DIR isn't set` when cargo did not set it).

4. **Embed it.** `cli/src/plugin.rs` holds the file as `PACKED_PLUGIN`, through `include_bytes!(concat!(env!("OUT_DIR"), "/Tether.rbxm"))`. This is the [packed plugin](README.md#packed-plugin). `plugin.rs` declares `mod pack` only under `#[cfg(test)]`: the binary never packs at run time, and the test `the_embedded_plugin_is_the_plugin_folder_packed` checks that the embedded bytes equal a fresh pack of `plugin/`.

### What `plugin/` packs into

| On disk | In the packed plugin |
| --- | --- |
| `plugin/init.server.luau` | the root: `Script` named `Tether`, its `Source` |
| `<Name>.luau`, in any folder | `ModuleScript <Name>` under that folder's instance |
| `<Name>.server.luau` | `Script <Name>` |
| `<Name>.client.luau` | `LocalScript <Name>` |
| `<Folder>/` with `init.server.luau` | `Script <Folder>`, the folder's entries as its children |
| `<Folder>/` with `init.luau` (and no `init.server.luau`) | `ModuleScript <Folder>`, the folder's entries as its children (`Widget/`, `Packages/Flux/`) |
| `<Folder>/` with neither | `Folder <Folder>` (`Packages/`) |
| `plugin/tests/` | left out (only at the top: a `tests` folder deeper down is kept) |
| names starting with `.` | left out, files and folders |
| any other file (`.md`, `.lua`, `.json`, …) | left out |
| `init.luau` beside `init.server.luau` | `ModuleScript` named `init`, a child, since only the server script became the folder's instance |

The rules differ from the CLI's file reader ([reading-the-project.md](reading-the-project.md#what-each-file-becomes)): only `.luau` is read, there are no `.local`, `.legacy` or `.plugin` endings (`X.local.luau` would become a `ModuleScript` named `X.local`), no meta files and no model files.

## Walkthrough: `tether plugin install` and `uninstall`

1. **Parse.** `arguments::parse` (`cli/src/arguments.rs`) takes `plugin` followed by exactly one word: `install` gives `Command::Plugin(Plugin::Install)`, `uninstall` gives `Command::Plugin(Plugin::Uninstall)`. Anything else, including nothing or a second word, is "`tether plugin` takes `install` or `uninstall`", printed by `main` with the help text, exit code 1.

2. **Find the plugins folder.** `commands::plugin` (`cli/src/commands.rs`) first calls `studio::plugins_folder` (`cli/src/studio.rs`), for both actions:

   ```text
   plugins_folder():
       system = macOS / Windows / other, fixed when the binary was compiled
       macOS   -> $HOME/Documents/Roblox/Plugins            # HOME unset or empty: "HOME is not set"
       Windows -> %LOCALAPPDATA%\Roblox\Plugins             # unset or empty: "LOCALAPPDATA is not set"
       other   -> error "Roblox Studio does not run on this system"
   ```

   The folder is not checked for existence here. On a system other than macOS or Windows both actions fail with that message.

3. **Install.** `plugin::install(folder)` (`cli/src/plugin.rs`):

   ```text
   install(folder):
       create folder and its parents                       # error "<folder>: <io error>"
       write PACKED_PLUGIN to folder/Tether.rbxm           # replaces an older file; error "<file>: <io error>"
       return folder/Tether.rbxm
   ```

   `commands::plugin` prints `Installed the Studio plugin at <file>. Restart Studio to load it.`

4. **Uninstall.** `plugin::uninstall(folder)`:

   ```text
   uninstall(folder):
       delete folder/Tether.rbxm
           ok        -> Some(file)      # prints "Removed <file>."
           not found -> None            # prints "The Studio plugin was not installed."
           other     -> error "<file>: <io error>"
   ```

   Only `Tether.rbxm` is touched; the plugins folder stays, even if it is left empty.

`serve --open` uses the same folder and file name to warn when the plugin is missing ([serve.md](serve.md)).
