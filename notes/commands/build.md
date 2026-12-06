# `tether build`

Builds the [project](README.md#project) into one Roblox binary file: a place (`.rbxl`) when the project's root is a `DataModel`, a model (`.rbxm`) otherwise. It reads the files, never Studio, and leaves behind only the output file.

## In and out

- Arguments: `--output FILE` (required), `--project FILE` (default `default.project.json` in the current folder), `--strict`.
- Read: the project file and everything it points at ([reading-the-project.md](reading-the-project.md)).
- Written: `FILE`, and any missing folders above it.
- Ends:
  - Success: `Built <FILE>` on stdout, exit code 0.
  - Failure: `error: <problem>` on stderr, exit code 1. Warnings (`warning: ...`) go to stderr either way.

## Walkthrough

1. **Parse the arguments.** `main` (`cli/src/main.rs`) passes everything after the program name to `arguments::parse` (`cli/src/arguments.rs`).

   ```text
   parse(["build", rest...]):
       allowed = ["--project", "--output", "--strict"]
       for option in rest, in any order:
           option not in allowed -> error "`<option>` is not an option of `tether build`"
           "--project" | "--output" -> take the next word as its value
                                       # none left: error "`<option>` needs a value"
           "--strict" -> strict = true
       project = --project ?? "default.project.json"
       output  = --output  ?? error "`tether build` needs --output FILE"
       return Command::Build(Build { project, output, strict })
   ```

   A repeated option keeps its last value. A parse error is printed by `main` as `error: <problem>`, a blank line, and the whole help text, then exit code 1.

2. **Read the project.** `commands::build` (`cli/src/commands.rs`) calls `commands::loaded`, then `commands::read(project, Authority::Files)`: the whole stage in [reading-the-project.md](reading-the-project.md). It returns the [core](README.md#core), whose [tree](README.md#tree) holds the project, and the [files view](README.md#files-view). The [authority](README.md#authority) does not matter here: the single accept has nothing to conflict with.

3. **Report what was [lost](README.md#lost).** `commands::warn_of_what_was_lost` prints, for each `(file, Lost)` in `files.lost`:

   ```text
   warning: <file relative to the project folder>: <Lost::says()>
   ```

   and, when there was at least one, a closing line:

   ```text
   warning: the properties above were not read, because this tether is older than the Studio that saved them. Update tether.
   ```

   It returns whether anything was lost. A file outside the project folder is shown with its full path (`commands::shown`). The wording of each loss and why a property is lost are in [reading-the-project.md, Model files the reader cannot fully decode](reading-the-project.md#model-files-the-reader-cannot-fully-decode).

4. **Apply `--strict`.** When something was lost and `--strict` was given, the build stops with `some model files were not fully read, and --strict was given`, after the warnings. Without `--strict` it goes on, and the lost properties are absent from the output.

5. **Check the output's ending.** `place::ending` (`cli/src/place.rs`) gives `rbxl` when the tree's root is a `DataModel` and `rbxm` otherwise. The output's extension must be exactly that string (the comparison is case-sensitive, and a name without an extension fails):

   ```text
   this project builds a .<ending> file; give --output a name ending in .<ending>
   ```

   The check exists because the two endings hold different things (next step). The ending is taken from the tree, so a wrong one is reported after the whole project has been read and the lost-property warnings printed.

6. **Produce the bytes.** `place::built(tree)`:

   ```text
   place::built(tree):
       root = tree.root()             or error "the project describes no instances"
       instance = tree.instance(root) or error "the project's root is missing"
       roots = instance.class == "DataModel" ? instance's children : [instance]
       return binary::write(tree.dom(), roots, Packing::Compressed)
   ```

   A place file has no `DataModel` instance in it: its top-level instances are the services (and anything else the project put directly under the root), so those are written as the roots. A model file holds the root itself. `binary::write` (`cli/src/binary.rs`) serializes with rbx-binary using LZ4 compression. What is written is the [instance](README.md#instance) data in the tree as it is: every property read from files and from the project file, and `Ref` properties (including those turned back from [links](README.md#link)). The tree's [unknown properties](README.md#unknown-properties) lists and [open node](README.md#open-node) marks are not part of the file. Both error messages are unreachable after a successful read, which always adds a root.

7. **Write the file.** `commands::written(output, bytes)` creates the output's parent folders (`fs::create_dir_all`, skipped when the path has no parent folder), then writes the bytes, replacing any file there. Errors are `<folder>: <io error>` or `<file>: <io error>`.

8. **Report.** `Built <output>` on stdout, as the path was given. `main` returns exit code 0.

## The launch build is not this

`serve --open` builds the place through `place::built_to_launch`, which differs from `place::built`: it adds a [launch key](README.md#launch-key) attribute to `ServerStorage` and writes to the [cached place](README.md#cached-place). That is described in [serve.md](serve.md).
