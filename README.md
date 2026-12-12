# tether

tether keeps a Roblox project's files and a Studio place in step, in both directions. Scripts, folders, properties and whole models edited in Studio land in files; files saved in an editor land in Studio.

It reads Rojo's project format (`default.project.json`, `init` files, `.meta.json`, `.rbxm`), so an existing Rojo project serves without changes.

## Status

| Part | State |
| --- | --- |
| CLI (`cli/`) | Unit and integration tests throughout, which CI runs on Linux and Windows. No test opens Studio: where a test needs a Studio window, the test itself plays the plugin's part, sending the messages a window would send through a whole session and checking what the CLI answers and writes. |
| Studio plugin (`plugin/`) | Run in Studio on macOS against a place of about 300,000 instances. Type-checks under `luau-lsp` in strict mode with the new solver; the modules listed in `notes/litmus.md` have specs in `plugin/Tests/`, which CI runs on Lune, outside Studio. Nothing in CI runs the plugin against the CLI; that is checked by hand in Studio. |
| Windows | Paths and the Studio launch are written for it, and CI runs the CLI's tests on Windows, which cover the paths, the plugins folder and the place's lock file but never launch Studio. tether has never been used on Windows. |

## Getting started

Building needs Rust ([rustup](https://rustup.rs)); on Windows, also the Visual Studio C++ build tools that rustup offers to install.

```sh
cd cli && cargo build --release      # builds target/release/tether, with the plugin packed inside
tether plugin install                # writes TetherManagedPlugin.rbxm into Studio's plugins folder; restart Studio
tether serve --open                  # builds the place, opens it in Studio, and syncs
```

Without `--open`, open any place in Studio and press Connect in the Tether window. Studio asks once for permission to reach `127.0.0.1`.

The Tether window shows Syncing until the first sync has applied in Studio, then Live. A large first sync takes seconds: the plugin spreads its work across frames so Studio stays responsive, and Studio runs fewer frames while its window is in the background.

## Commands

| Command | What it does |
| --- | --- |
| `tether serve` | Syncs until stopped. |
| `tether build --output game.rbxl` | Writes the place (or `.rbxm` for a project whose root is not a `DataModel`). |
| `tether unpack --input game.rbxl` | Writes a place into the project's files, as a first sync that Studio wins would, services' own properties included. |
| `tether sourcemap [--output FILE] [--watch]` | Writes a Rojo-format sourcemap for `luau-lsp`: scripts and the instances that hold them, or every instance with `--include-non-scripts`. |
| `tether plugin install` / `uninstall` | Adds or removes the Studio plugin. `install --output FILE` writes it to FILE instead, for a setup script that places plugins itself. |
| `tether setup` | Lets git diff and merge `.rbxm` files through tether, in this clone. See [Model files in git](#model-files-in-git). |
| `tether diff FILE` | Prints a model file as text. Git runs it to show a `.rbxm` change. |
| `tether merge ANCESTOR OURS THEIRS [--output FILE]` | Merges two versions of a model file. Git runs it to merge a `.rbxm`. |

| Option | Applies to | Meaning |
| --- | --- | --- |
| `--project FILE` | all | The project file, or a folder holding `default.project.json`. Defaults to the current folder. |
| `--mode two-way\|files\|studio` | `serve` | `files`: files → Studio only. `studio`: Studio → files only (file edits are not read). Default `two-way`. |
| `--auth studio\|files` | `serve` | Which side wins the first sync, and wins when both changed the same thing. Default `studio`. |
| `--open` | `serve` | Builds the place into tether's cache folder and opens it in Studio. Skipped when Studio already has that place open. |
| `--sourcemap FILE` | `serve` | Keeps a sourcemap at `FILE` up to date while serving. |
| `--include-non-scripts` | `serve`, `sourcemap` | The sourcemap lists every instance, not only scripts and the instances that hold them. |
| `--yes` | `serve`, `unpack` | Does not ask before a first sync deletes files or overwrites model files. |
| `--until-stdin-closes` | `serve` | Stops, after writing what is waiting, when standard input closes, as when the program that started it exits. Needs `--yes`, since standard input cannot then answer a question. |
| `--input FILE` | `unpack` | The place to write into the files. |
| `--services-only` | `unpack` | Writes only the services' own properties and attributes, and leaves every other file as it is. |
| `--exact` | `unpack` | Gives each instance exactly the properties the place holds: a property the files lack is written, one the place lacks is removed. Unpack a place Studio saved to bring the files up to what the engine saves. |
| `--strict` | `build` | Fails when a model file was not fully read. |

## Moving a project to tether

A Rojo project tether can read serves as it is. A project it cannot read, such as one in a Rojo fork's format, moves over through a place file:

1. Build the place with the tool that reads the project today, as in `rojo build --output game.rbxl`.
2. Delete the files under each `$path` folder the project names, and keep the folders.
3. Run `tether unpack --input game.rbxl`.

`unpack` treats the place file as Studio in a first sync that Studio wins. It walks the same services, leaves out what the plugin leaves out (the current camera, instances with `Archivable` off), and writes everything in tether's layout, so any subtree without scripts becomes one `.model.json` or `.rbxm`. It also writes each service's own properties and attributes into the service's `init.meta.json`, which a live sync never does. Rojo's `Rojo_Id` and `Rojo_Target_` attributes in the place become references and are removed; one that points at nothing is removed with a warning. A service the project names but the place lacks keeps its files, with a warning. Before deleting a file or overwriting a model file it lists them and asks, as `serve` does; `--yes` skips the question.

Without step 2, `unpack` works on a project tether can read and changes only what differs. Directories it read stay directories, so the files keep their old layout where they already match.

## What to expect

### The first sync

When Studio connects, its place and the files usually differ. One side wins. `--mode files` and `--mode studio` decide it themselves, for the files and for Studio. In two-way mode `--auth` decides:

1. **Studio wins (default).** The files are changed to match Studio. Before deleting a file or overwriting a model file, tether lists the paths in the terminal and asks `Go ahead? [y/N]`. Declining leaves both sides untouched and drops the connection. When the terminal is not interactive, tether refuses unless `--yes` was given. Nothing in Studio is ever destroyed by a Studio-wins first sync.
2. **Files win.** Studio is changed to match the files. Instances in Studio that the files do not have are destroyed, except under a node marked `$ignoreUnknownInstances`, where they are left alone.

Studio makes some instances itself under the services: `StarterPlayerScripts` and `StarterCharacterScripts` under `StarterPlayer`, and the `Terrain` under `Workspace`. When the project gives that service a folder, they sync like anything else in it; the terrain is stored as `Terrain.rbxm`, voxels included. Until the files hold one of them, Studio's is the only copy, so the first sync takes it into the files whichever side wins (`--mode files`, which never writes files, leaves it alone in Studio).

A place opened by `--open` was built from the files moments earlier, so its instances are matched to the tree by position, without uploading them. Where Studio changed the place while loading it, only what lies below each instance whose children differ is uploaded and compared, and the files win it in two-way mode.

Whatever a first sync changes in Studio is one step in Studio's undo history, "Sync with Tether". Undoing it puts the place back as it was before the sync, script sources included, and disconnects the window, so the files are left as they are. Later patches from the files are recorded one by one, so undoing one in Studio undoes it in the files too.

### While serving

- A saved file reaches Studio about 30 ms after the last write of a burst. A change too large to apply in one frame, such as a branch switch, shows Syncing until it has applied.
- A Studio change reaches its file after one second of quiet, or five seconds at most during a long drag. The write is always the current state, never a replay of intermediate steps.
- A paste or drop is sent whole, as one change. One larger than 8,000 instances shows Syncing, with the step it is in (reading changes, serializing, resolving), until tether has taken it; closing Studio before then can lose all of it.
- When both sides change the same property between syncs, the `--auth` side wins and the other side is put back.
- Changes made from Studio that the files cannot hold are refused:
  - Renaming, moving or deleting something the project file names (a service, a `$path` root) is put back in Studio, with a notice in the Tether window.
  - Editing a property of a node declared in the project file is put back, without a notice.
  - An instance added where the files take no children stays in Studio but is not saved, with a notice in the Tether window. That is under a node marked `$ignoreUnknownInstances`, under a node declared in the project file, and under a script file the project names directly.
- A window whose connection drops, as when the computer sleeps, picks up where it was when it reconnects to the same `serve`: what changed on either side meanwhile is exchanged, without syncing the whole place again. Restarting `serve` makes the next connection a first sync.
- Several Studio windows can connect to one `serve`. In two-way mode, a window that connects while another is live takes the tree as it stands, as if files had won, whatever `--auth` says.
- Each project gets its own port in 34900–34903, so up to 4 projects serve at once.
- Changing the project file while serving asks for a restart.
- Stopping `serve` with Ctrl+C writes what is still waiting before it exits. A program that starts `serve` can stop it the same way by closing its input, with `--until-stdin-closes`.

### What tether will not do to your files

- It deletes only files it read or wrote itself during this run. A directory is removed only when empty.
- It never overwrites a file it did not know about; it prints a note and leaves the file.
- It does not rewrite a file whose contents are already right, so a save does not echo back as a change.
- A script or `.txt` file keeps its line endings (`CRLF` stays `CRLF`).
- The server listens on `127.0.0.1` only, and refuses requests from web pages (any request carrying an `Origin`, or a `Host` that is not the local address).

## File layout

| Instance | Files |
| --- | --- |
| `ModuleScript` | `Name.luau`, or `Name.json` for one read from JSON |
| `Script`, `LocalScript` | `Name.server.luau`, `Name.client.luau`, `Name.local.luau`, `Name.legacy.luau`, `Name.plugin.luau`, by class and `RunContext`, following Rojo's `emitLegacyScripts` rule |
| Script with children | `Name/init.luau` (or `init.server.luau`, …) and the children beside it |
| An instance `syncbackRules.models` names | `Name.rbxm` holding the whole subtree, scripts included |
| `Folder` | `Name/`, with `.gitkeep` when empty |
| `StringValue` without children | `Name.txt` holding its `Value`, read back with `CRLF` as `LF` like a script |
| Any other instance with a script somewhere below it | `Name/init.rbxm` holding the instance alone, and the children beside it |
| Any other instance whose subtree holds binary data (meshes, unions, terrain), an animation, a property tether cannot read or a value JSON cannot hold, or would take more than 64 KB as JSON | `Name.rbxm` holding the whole subtree |
| Any other instance | `Name.model.json` holding the whole subtree as text |

Consequences worth knowing:

- Adding the first script under a model in Studio turns `Name.rbxm` into a `Name/` directory, and removing the last one turns it back. Every script is therefore a text file, except under a model file the project names with `$path` or with `syncbackRules.models`: that stays one file, scripts included.
- `syncbackRules.models` in the project file lists instances to keep as one model file each, as globs over instance paths from the root: `"models": ["ServerStorage/Cutscenes/*/FX"]`. `*` stays within one instance name and `**` crosses any number. Its use is a deep subtree whose folders would make paths too long for Windows. The cost is that scripts inside the model file cannot be searched, diffed or formatted, so keep the globs narrow. A subtree already on disk changes form the next time tether lays it out, not when the rule is edited.
- `syncbackRules.ignoreTrees` lists instance paths from the root whose files tether never writes or deletes from Studio or a place file, such as folders another tool installs: `"ignoreTrees": ["ReplicatedStorage/Packages"]`. A path holds itself and everything below it, matched by whole names, so `Packages` does not hold `PackagesOld`. Changes flow from the files to Studio as usual; a change made in Studio inside one is put back.
- A subtree moves between `Name.model.json` and `Name.rbxm` whenever it is written and the rule above gives the other form, as when a mesh is added to it or it grows past 64 KB. The 64 KB limit keeps every `.model.json` short enough to review in a pull request; on AnimeExpeditions the subtrees past it are particle effects, where one `ParticleEmitter` writes about 15 KB.
- In a `.model.json`, a reference between two of its instances names the target's `id`, as in `"PrimaryPart": { "Ref": "Body" }`. An instance gets an id only when something in the file points at it, its name at first, and keeps it through renames. Rojo reads the rest of the format but not these references.
- A directory with no file anywhere beneath it is not read, because git cannot store one and a fresh clone lacks it. Deleting a folder's last file therefore removes the folder from Studio. An empty `Folder` made in Studio keeps its `.gitkeep`, and a directory the project file names with `$path` is read even when empty.
- Properties of scripts and folders live in `Name.meta.json` / `init.meta.json` (`properties`, `attributes`, `className`, `name`, `ignoreUnknownInstances`). A value equal to the class default is left out.
- A script read from a `.lua` file is written back as `.luau`, and the `.lua` file is removed. That includes `init.lua`. A `.lua` file the project file names directly with `$path` keeps its name.
- A file keeps its name until its instance is renamed. Names a filesystem refuses (`a/b`, `CON`, `init`, a trailing dot) are written with `_` and the real name goes in the meta file's `name`. Siblings that share a name, or whose names differ only by case, get `.__2`, `.__3`, as Rojo+ names them, and are read back in that order. Of names differing only by case, the one first by its bytes (`Door` before `door`) goes unnumbered, so unpacking a place into an empty folder always gives the same names.
- A reference that crosses files (a `PrimaryPart` or a weld's `Part0` pointing into a sibling file) is stored as Rojo's `Rojo_Id` and `Rojo_Target_<Property>` attributes and turned back into a reference on reading. When copies share an id, each reference goes to the instance nearest it that carries the id. The attributes never appear in Studio.
- Project file settings read: `name`, `tree`, `emitLegacyScripts`, `globIgnorePaths`, `syncbackRules.models`, `syncbackRules.ignoreTrees`, and in the tree `$className`, `$path`, `$properties`, `$attributes`, `$ignoreUnknownInstances`. Rojo's serve settings and its other syncback rules are accepted with a warning and ignored.
- A nested project is read as Rojo reads it: a `$path` to a `*.project.json`, a `*.project.json` file in a folder, or a folder holding `default.project.json` (as each Wally package does) becomes that project's tree, named by its `name`, with its own `globIgnorePaths` and `emitLegacyScripts`. What it names with `$path` is pinned, as the outer project's paths are. Editing a nested project file while serving asks for a restart.
- A require through a `.luaurc` alias reaches Studio as a `@game` path, because Studio resolves only `@game` and `@self`. With `"packages": "./Packages"` in `.luaurc` and that folder at `ReplicatedStorage/Packages`, `require("@packages/Signal")` in a file is `require("@game/ReplicatedStorage/Packages/Signal")` in Studio and in a built place. The alias is looked up in the nearest `.luaurc` above the file, as Luau does, and only an alias whose folder is in the tree is changed. Coming back, a `@game` path that an alias covers is written to the file with that alias, the deepest one when several do, even when the path was typed as `@game/...`. Scripts inside a model file keep their `@game` paths. A changed `.luaurc` needs a restart.
- A `.json` file becomes a `ModuleScript` that returns its data, with the same generated source as Rojo's. It is read-only from Studio: an edit to its source or name, or a move, is put back with a notice, and nothing can be added under it. Its other properties go to its meta file, and removing it deletes the file.

## Model files in git

A `.rbxm` is binary, so git can neither show nor merge a change to it by itself. `tether setup`, run once in each clone, hands both jobs to tether: it sets `diff=tether merge=tether` on the `*.rbxm` line of `.gitattributes` (keeping Git LFS's `filter=lfs`), and defines both drivers in the clone's own git config, which git never shares. Commit `.gitattributes`.

- `git diff` and `git log -p` show a `.rbxm` as its instances in `.model.json` form, with binary data as its length and hash.
- `git merge` merges a `.rbxm` instance by instance and property by property. Where both sides changed the same property, name, parent, or an instance one side removed, the file keeps ours, git marks it as conflicted, and tether lists each conflict. A file tether cannot fully read, or that both sides added, is left as ours to merge by hand.
- Files in Git LFS work: tether takes each version out of LFS and stores the merge back in it.

GitHub runs neither driver. When a pull request reports a conflict in a `.rbxm`, merge the base branch into it locally, where tether merges the file, and push. Merge rather than rebase, so each conflict is met once.

## Model files that are newer than tether

Studio's file format gains property types faster than any outside reader learns them. tether reads `.rbxm` files with [rbx-dom](https://github.com/rojo-rbx/rbx-dom), so a model saved by a newer Studio can hold properties this tether cannot read. Those files are fine; the reader is behind.

**Reading.** tether reads everything else in the file and lists what it skipped, by file, class and property:

```
warning: src/Car.rbxm: Part.Transparency is saved as type 0x7f, which this tether cannot read
```

`tether build` prints the list and still builds; the skipped properties take Studio's defaults in the built place. `tether build --strict` fails instead, which is the right setting for CI. Skipped properties are never compared during sync, so they cannot cause a file to be rewritten by themselves.

**Writing.** When Studio changes a model whose file holds unread properties, tether has two paths:

1. *Property values changed, or an instance inside the file was renamed.* The file is patched in place: only the changed property's chunk is replaced and every other byte, including what tether cannot read, is kept. The result is read back and compared before it replaces the file.
2. *Instances were added, removed or moved, a reference changed, or the model has references into other files.* The file is rewritten from what tether read, without the unread properties, and tether says so:

```
src/Car.rbxm was rewritten without Part.Transparency, which this tether cannot read (its instances were added, removed, moved or renamed). Update tether, then save the model from Studio again.
```

**Fixing a build that is missing properties.**

1. Run `tether build --strict` to see every affected file and property.
2. Update tether; a newer rbx-dom usually reads the property. Build again.
3. If a file was rewritten without a property (the second message above), the value survives in two places: version control, and Studio. Either restore the file from version control, or update tether and connect Studio with the default `--auth studio`: the first sync finds the property missing from the file and writes it back.
4. Until a tether that reads the property exists, leave that model alone in Studio while serving, or change only its property values.

**How Rojo and Argon handle the same case** (checked December 2026). Neither updates a model file with only the properties it understands. Rojo's two-way sync writes back script `Source` and nothing else; `rojo syncback` re-serializes each file through rbx-dom, which drops whatever was not decoded without saying so. Argon does not write model files. In-place patching is tether's own, in `cli/src/binary/patch.rs`.

## What does not sync

- `Workspace.CurrentCamera`, instances with `Archivable` off, and the `TouchInterest` Studio puts under a tool's or accessory's handle, which it never saves.
- Properties of services and of nodes declared in the project file go files → Studio only. To bring service properties edited in Studio into the files, save the place to a file (File > Save to File) and run `tether unpack --input game.rbxl --services-only`.
- Properties Studio never saves and only the engine sets, such as `Sound.IsLoaded` or a `GuiObject`'s `AbsoluteSize`.
- What Studio makes anew when it loads a place: the physics caches it saves with each part (`UnscaledCofm`, `UnscaledVolume`, `UnscaledVolInertiaDiags` and `UnscaledVolInertiaOffDiags`), and each instance's `UniqueId` and `HistoryId`. tether leaves them out of everything it reads, so they are never written, compared or built. A model file patched in place keeps the ones it already held. `InertiaMigrated` is kept: a place holds both values, so it is a part's own state rather than a cache.
- Attributes and tags changed in Studio are picked up when another property of that instance changes, or while it is selected; Studio does not announce them the way it announces properties.
- `.rbxmx`, `.csv` and TOML data modules are not read.
- `serve` needs a project whose root is a `DataModel`. `build` and `sourcemap` take any project.
- The order of children is not synced. Children declared in the project file keep the project's order; children read from a directory are ordered by file name, with `Part.__2` before `Part.__10`.
- Publishing through Open Cloud is not built.

## Known problems

`notes/open-problems.md` lists the problems found in the code that are not fixed yet, the ones that can lose data first.

## How it works

The CLI owns one tree of instances (`cli/src/core`). Files and each Studio window are views of it; the built place and the sourcemap are outputs. A single loop (`cli/src/commands/serve.rs`) owns the tree and both views; the file watcher and the sockets only post events to it, and the views never call each other.

Every change, from either side, is a patch against a revision of the tree. The core accepts what still applies, rejects the rest by name, and the origin is told what to put back. Because a write to disk is a projection of the tree rather than a queue of edits, a burst of Studio changes costs one write per file.

The plugin talks to the CLI over one WebSocket on localhost. Instances cross it as `.rbxm` bytes, produced and consumed by Studio's own serializer, so the plugin never needs a table of property types. Messages are a JSON header followed by that payload; the plugin sends its instances ahead of the message, one `part` frame per segment.

| Path | Holds |
| --- | --- |
| `cli/src/core` | The tree, patches, comparison, the revision journal. |
| `cli/src/files` | Reading the project into the tree, the layout rules, the write path, cross-file links. |
| `cli/src/binary` | Reading `.rbxm` with a list of what was skipped; in-place patching. |
| `cli/src/server` | The local endpoint, the wire format, the per-window session. |
| `cli/src/studio.rs`, `cli/src/plugin` | Finding and launching Studio; packing and installing the plugin. |
| `plugin/` | The Studio plugin. `Packet/` turns a tree into what is sent, `Wire/` is the socket and its encoding, `Widget/` the window. `Tests/` is left out of the packed plugin. |
| `experiments/` | The experiment harness the design was measured with. |

## Developing

```sh
cd cli && cargo test                 # the CLI
litmus test --standalone             # the plugin's specs, on Lune
```

The specs need the tools `rokit.toml` pins (`rokit install`) and the litmus library (`git submodule update --init`).

The plugin is packed into the binary at build time from `plugin/`, so `tether plugin install` always installs the plugin that matches the CLI.

CI (`.github/workflows/ci.yml`) runs on every pull request and push to `main`: `cargo fmt`, `clippy` with warnings as errors and the tests, on Linux and Windows, and the plugin's specs. Pushing a tag `vX.Y.Z` that matches `version` in `cli/Cargo.toml` runs `.github/workflows/release.yml`, which builds `tether` for Linux x86-64, macOS arm64 and Windows x86-64, and publishes them as a GitHub release, one zip each, named as Rokit expects. When the release already exists, as when a build made on a developer's machine was published first, the zips are added to it.

The plugin's images are in `images/`. After adding or changing one, run `ferry sync`: it uploads the new images to the group in `ferry.toml` and writes their asset ids to `plugin/Widget/ImageIds.luau`, and `ferry.lock.toml` remembers what was uploaded. Commit all three. Ferry is installed globally (`rokit add --global wobletstudios/ferry`) and reads its Open Cloud key from `FERRY_API_KEY`, or from a `.env` file in the repo root, which git ignores.

`default.project.json` and `.vscode/settings.json` are for the Luau language server only. The project file marks the repo as Roblox code. The settings turn on the new type solver, which Flux in `plugin/Packages` is written for, and stop the server from calling `rojo`, which this repo does not pin. The build reads neither.
