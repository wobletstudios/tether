# `tether unpack`

Writes a place file into the [project](README.md#project)'s files. It is a Studio-wins first sync ([serve-first-sync.md](serve-first-sync.md)) in which the place file stands in for Studio: the same anchors, the same instances left out, the same comparison, the same `fitted` rules and the same question in the terminal. No Studio and no plugin are involved.

Its use is moving a project to tether from files tether cannot read, such as a Rojo fork's format: build the place with the old tool, delete the files under the project's `$path` folders, and unpack.

## In and out

- Arguments: `--input FILE` (required), `--project FILE` (default `default.project.json` in the current folder), `--yes`.
- Read: the project file and everything it points at ([reading-the-project.md](reading-the-project.md)), and `FILE`.
- Written: the project's files, through the files view's write path ([serve-studio-to-files.md](serve-studio-to-files.md)). `FILE` is not changed.
- Ends:
  - Success: `Unpacked <FILE>: <n> files written, <m> deleted.` on stdout, exit code 0.
  - Failure: `error: <problem>` on stderr, exit code 1. Declining the question ends with `error: nothing was unpacked`, with no file changed.

## Walkthrough

1. **Parse the arguments.** As for `build` ([build.md](build.md), step 1), with `allowed = ["--project", "--input", "--yes"]`. A missing `--input` is `` `tether unpack` needs --input FILE ``.

2. **Read the project.** `commands::unpack::unpack` (`cli/src/commands/unpack.rs`) loads the project and refuses one whose root is not a `DataModel`, with the same wording as `serve`. Then `commands::read(project, Authority::Studio)` and `warn_of_what_was_lost`, as in `build`. A project with files tether cannot read stops here; that is why a migration deletes them first.

3. **Read the place.** `binary::read`, then each [lost](README.md#lost) property is printed as `warning: <FILE>: <Lost::says()>`, then `binary::fragment` makes the [fragment](README.md#fragment) and marks those properties [unknown](README.md#unknown-properties) on every instance of their class, as an upload from Studio is.

   A place built by Rojo can carry Rojo's [link](README.md#link) attributes, which tether keeps out of Studio. `without_links` turns them into references with `links::resolved(place, elsewhere: none)` ([reading-the-project.md, Links](reading-the-project.md#links)), which also removes every `Rojo_Id`, and then removes the `Rojo_Target_<Property>` attribute of each reference left unresolved (`links::unpoint`). Unless that property already holds a reference, it prints one of:

   - `warning: <FILE>: <path>.<Property> points at an instance that is not in the place, so it is left unset`
   - `warning: <FILE>: <path>.<Property> points at an id that <n> instances share, so it is left unset`

   The files then carry link attributes only where a reference crosses files, with ids the writer gives.

4. **Walk the place.** `place::walk(tree, fragment)` (`cli/src/place.rs`) does in Rust what the plugin's `Upload.pull` does in Studio (serve-first-sync.md, step 8):

   ```text
   walk(tree, place):
       camera = the Ref in the place's Workspace's CurrentCamera, if any
       for anchor in server::client::anchors(tree):             # the anchors a pull asks for
           found = resolved(place, anchor.path), or: absent += anchor.id; continue
           roots = children of found, without:
               a service, when found is the place's root
               a child whose name anchor.names lacks, when anchor.open
               a never-synced child
           prune(root) for each root                         # destroys never-synced descendants
           anchored += Anchored { id: anchor.id, roots }

   resolved(place, path):
       at = the place's root
       for step in path: at = the first child of at whose class is step.class,
                              else the first whose name is step.name, else none

   never synced: Archivable is false, the class is Terrain, StarterPlayerScripts or
                 StarterCharacterScripts (CLASSES_NEVER_SYNCED_LUAU_LEAVES_OUT), or it is the camera
   ```

   - `resolved` uses one rule at every level. In Studio, a step directly under `game` is `GetService`, which finds a service even when the place never saved it; in a file, a service is there only if it was saved.
   - Every anchor in `absent` is printed as `warning: <tree path> is not in <FILE>, so its files are left as they are`. Nothing under it is compared or removed.
   - The list of never-synced classes must match `CLASSES_LEFT_OUT` in `plugin/NeverSynced.luau`. A place saved by Studio holds no instance with `Archivable` off, so that rule only matters for files written by other tools.

5. **Compare.** `compare::compare_anchors(tree, fragment, walk.anchored)` ([accepting-a-patch.md](accepting-a-patch.md)), then `difference.toward_tree(tree, fragment)` makes the patch. Extras under an open node are dropped, as in a first sync.

6. **Fit and ask.** `files.fitted(tree, patch)` takes out what the files cannot hold; each note is printed as `warning: <note>`. The notes say "from Studio", because `fitted` is worded for `serve`. Unless `--yes` was given, `commands::agrees_to` lists the files at stake and asks, with the lead `<FILE> differs from the files, and the place wins.` and, when nobody can be asked, `Pass --yes to allow it.` ([serve-first-sync.md, The confirmation in the terminal](serve-first-sync.md#the-confirmation-in-the-terminal)).

7. **Apply and write.** `core.accept(Origin::Client(0), revision, patch, fragment)`. The origin is `THE_PLACE_FILE`; the core's authority is Studio and the base is the current revision, so nothing is rejected. Then `files.reflect` queues the writes and `files.write` performs them at once, without the quiet period `serve` waits for. Each write note is printed as `warning: <note>`.

## What it shares, and where it differs from serve

| | `serve`, Studio wins | `unpack` |
| --- | --- | --- |
| Which instances | The plugin walks Studio. | `place::walk` walks the file, by the same rules. |
| An anchor the place lacks | Warned in the Tether window. | Warned on stderr. |
| Rejections | Put back in Studio. | Nothing to put back; the notes are printed. |
| Afterwards | Live sync. | Exits. |
