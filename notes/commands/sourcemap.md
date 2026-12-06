# `tether sourcemap`

Writes a [sourcemap](README.md#sourcemap): the [project](README.md#project)'s [tree](README.md#tree) as JSON, each [instance](README.md#instance) with its name, class and the files it came from, for tools such as `luau-lsp` to map instances to files. Without `--watch` it writes once and exits; with `--watch` it keeps the file current until the process is stopped.

## In and out

- Arguments: `--project FILE` (default `default.project.json` in the current folder), `--output FILE`, `--watch`. `--watch` needs `--output`.
- Read: the project and its files ([reading-the-project.md](reading-the-project.md)); with `--watch`, every file that changes under the watched roots afterwards.
- Written: `FILE` (and missing folders above it), or stdout when `--output` is not given.
- Ends:
  - One-shot: exit code 0 after writing, or `error: <problem>` on stderr and exit code 1.
  - `--watch`: prints `Keeping <FILE> up to date. Press Ctrl+C to stop.` and runs until the process is killed. There is no signal handling. It returns (exit code 0) only if the watcher's channel closes. Errors before the loop starts end it with `error: <problem>` and exit code 1.

## Walkthrough: one-shot

1. **Parse the arguments.** `arguments::parse` (`cli/src/arguments.rs`) allows `--project`, `--output` and `--watch` after `sourcemap`; any other word is "`<option>` is not an option of `tether sourcemap`". Without `--watch` the result is `Command::Sourcemap(Sourcemap { project, output })`, `output` optional. A parse error is printed with the help text and exits 1.

2. **Read the project.** `commands::sourcemap` (`cli/src/commands.rs`) calls `commands::loaded` and `commands::read(project, Authority::Files)` ([reading-the-project.md](reading-the-project.md)). Lost properties are not reported: neither form of `sourcemap` calls `warn_of_what_was_lost`.

3. **Make the text.** `sourcemap::written(tree, project.folder, paths_of: id -> files.paths(id))` (`cli/src/sourcemap.rs`), described in [What the sourcemap holds](#what-the-sourcemap-holds).

4. **Write it.** With `--output`, `commands::written` creates the missing parent folders and writes the text with no trailing newline (errors `<folder>: <io error>` or `<file>: <io error>`). Without, `println!` prints it to stdout followed by a newline. Nothing else is printed on success.

## Walkthrough: `--watch`

1. **Parse.** With `--watch`, `arguments::parse` returns `Command::KeepSourcemap(Watched { project, output })`; a missing `--output` is "`tether sourcemap --watch` needs --output FILE". `main` calls `commands::serve::keep_a_sourcemap` (`cli/src/commands/serve.rs`), which borrows `serve`'s `Session` with no Studio side.

2. **Read the project**, as in the one-shot form, with `Authority::Files`.

3. **Start watching.** `watch::start(files.watched(), report)` (`cli/src/files/watch.rs`) starts the file watcher; each [batch](README.md#batch) it reports is sent down an `mpsc` channel that the loop reads.

   ```text
   Files::watched():
       roots = [project.file] + the path of every source whose form is not Project
       return watch::covering(roots)        # sorted, without duplicates,
                                            # dropping any path inside another kept path
   ```

   Every file and folder read lies under some `$path`, so the [covering](README.md#covering) roots come down to the project file and each `$path` that is not inside another. A root that is a folder is watched recursively, a file non-recursively. A watcher error is `<root>: <error>`.

4. **Make the session.** `Session { core, files, clients: none, built: none, mode: Mode::Files, agrees_to_everything: false, sourcemap: Some(Kept::at(output)) }`. `Kept` holds the output path, the last text written (empty at first), and `is_stale` (true at first).

5. **Write the first sourcemap.** `Session::keep_the_sourcemap`, then the `Keeping ... up to date` line.

6. **Loop.**

   ```text
   for paths in channel:                    # blocks until the watcher reports a batch
       session.files_changed(paths)
       session.keep_the_sourcemap()
   ```

   `Session::files_changed`:

   ```text
   files_changed(paths):
       changes = files.changed(paths, core.tree, core.journal.revision())   # serve-files-to-studio.md
       for note in changes.notes: say("warn", note)                         # stderr "warn: <note>"
       for change in changes.changes:
           accepted = core.accept(Origin::Files, change.base, change.patch, &mut change.fragment)
                                                                            # accepting-a-patch.md
           files.settled(core.tree, change.arriving, accepted.applied, core.journal.revision())
           files.restore(core.tree, accepted.rejected, now)
           forward(accepted.applied)
   ```

   - `Files::changed`, which rereads each changed path into a [change](README.md#change), is described in [serve-files-to-studio.md](serve-files-to-studio.md). One of its notes matters here: an edit to the project file gives `warn: the project file changed; restart tether to use it`, and the sourcemap keeps the old project's shape.
   - `Core::accept` is described in [accepting-a-patch.md](accepting-a-patch.md). With `Authority::Files` and [origin](README.md#origin) `Files` the files always win, so the only rejections possible are `Missing` ones, which `Files::restore` skips, so `restore` changes nothing in this mode. The loop has no writing step: `write_what_is_due` is never called.
   - `Files::settled` records the [sources](README.md#source) and [links](README.md#link) of what arrived, as on the first read ([reading-the-project.md](reading-the-project.md), step 13).
   - `Session::forward` with no clients only decides staleness: when the [applied](README.md#applied) result is not empty and it added, removed or moved an instance, or renamed one, `Kept.is_stale = true`.

   `Session::keep_the_sourcemap`:

   ```text
   keep_the_sourcemap():
       if not kept.is_stale: return
       kept.is_stale = false
       text = sourcemap::written(core.tree, project.folder, id -> files.paths(id))
       if text == kept.text: return              # unchanged; the file is not touched
       written(kept.path, text)
           ok    -> kept.text = text
           error -> stderr "warning: <problem>"  # retried only when the map next goes stale
   ```

## What the sourcemap holds

`sourcemap::written` walks the tree from its root (`tree.root()`; an empty tree gives `{}`) and serializes each instance as compact JSON (`serde_json::to_string`):

| Field | Value | Left out when |
| --- | --- | --- |
| `name` | the instance's name | never |
| `className` | its class | never |
| `filePaths` | its files, from `paths_of(id)` | empty |
| `children` | the same, for each child in tree order | empty |

Children come in tree order: project nodes in the project file's order, a folder's entries in file-name order, a model's instances in the order the model file stores them.

Each path is made relative to the project folder (`strip_prefix(project.folder)`) and its components joined with `/`, so the separator is `/` on every system. A path outside the project folder (from a `$path` with `..`) is not stripped and is written with all its components, see [Edge cases](#edge-cases).

### Which files a node lists

`Files::paths(id)` (`cli/src/files.rs`), in order:

1. No [source](README.md#source) for this id: `[]`. These are the instances inside a model file, other than its root.
2. A `Project` [form](README.md#form) source: the project file when the id is the tree's root, `[]` for every other project node. A service declared in the project file has no file of its own.
3. Otherwise `Source::file()`, then the [meta file](README.md#meta-file) when it is one of the files [seen](README.md#seen):

| Source | `Source::file()` | Meta file listed when seen |
| --- | --- | --- |
| `Script(kind)`, not [nested](README.md#nested) | the script file | `<stem>.meta.json` beside it |
| `Model`, not nested | the `.rbxm` file | (never read, so never listed) |
| `Script(kind)`, nested | `<folder>/init<kind's ending>` | `<folder>/init.meta.json` |
| `Model`, nested | `<folder>/init.rbxm` | `<folder>/init.meta.json` |
| `Directory` | none | `<folder>/init.meta.json` |

A folder without an `init.meta.json` therefore lists no files.

## Watching

`watch::start(roots, report)`:

```text
watch::start(roots, report):
    watcher = notify's recommended watcher
              on each event that is not an access: send each of its paths to `events`
    for root in roots: watch root, recursive when it is a folder
    spawn a thread:
        loop:
            first = events.recv()                      # wait for the first path
            batch = [first]; started = now
            while now - started < LONGEST_BATCH (250 ms):
                next = events.recv_timeout(QUIET_FOR (30 ms))
                    path    -> batch += path
                    timeout -> stop collecting
            report(batch sorted, duplicates removed)
```

A batch closes after 30 ms without a new path, or once 250 ms have passed since its first path (checked between receives, so the last wait can end up to 30 ms later). Saving several files at once therefore arrives as one batch and one sourcemap rewrite. The returned `Watch` owns the watcher; `keep_a_sourcemap` holds it in `_watch` for as long as the loop runs.

## Edge cases

- A change that only sets properties (an edited script, a changed meta file) does not make the sourcemap stale, because `forward` looks only at added, removed, moved and renamed instances. A meta file created beside an existing script, or deleted, changes what `Files::paths` lists for that script, but unless it also renames the script the sourcemap is not rewritten until some other change makes it stale.
- A nested script read from a `.lua` init file (`init.lua`, `init.server.lua`, …) is listed as the `.luau` name, because `Source::file()` builds the name from `Script::ending()`, which only gives `.luau` endings. That file does not exist.
- A path outside the project folder keeps its root component, and joining the components with `/` doubles the leading separator on Unix (`/work/shared/x.luau` becomes `//work/shared/x.luau`).
- When `$path` names a single file, only that file is watched, so a meta file beside it is not.
