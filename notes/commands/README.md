# Command walkthroughs

Each file here follows one tether command through the code, in the order things run, across module boundaries and across the wire to the Studio plugin. They are for someone about to read or change the code. The repo's `README.md` is the overview for someone using tether.

## Files

Read in this order; each file assumes the ones above it.

| File | Follows |
| --- | --- |
| [reading-the-project.md](reading-the-project.md) | The stage `build`, `sourcemap` and `serve` all start with: the project file and its folders become the tree. |
| [accepting-a-patch.md](accepting-a-patch.md) | The stage every change goes through: `Core::accept`, conflicts, rejections, and the comparison that turns a difference into a patch. |
| [build.md](build.md) | `tether build`. |
| [sourcemap.md](sourcemap.md) | `tether sourcemap`, one-shot and `--watch`. |
| [plugin.md](plugin.md) | `tether plugin install` and `uninstall`, and how the plugin is packed into the binary. |
| [serve.md](serve.md) | `tether serve`: start-up, `--open`, the endpoint, the event loop, modes, how it ends. |
| [serve-first-sync.md](serve-first-sync.md) | One Studio window, from finding the server to being live. |
| [serve-files-to-studio.md](serve-files-to-studio.md) | One saved file, from the filesystem to every live window. |
| [serve-studio-to-files.md](serve-studio-to-files.md) | One edit in Studio, from the engine's event to bytes on disk, and what is put back. |
| [patching-a-model-in-place.md](patching-a-model-in-place.md) | How a property's values are replaced inside a `.rbxm` without rewriting the rest. |

## Conventions

- Rust is named `module::function` and lives under `cli/src`. Luau is named `Module.function` and lives under `plugin/`.
- Fenced `text` blocks are pseudo code. They use the code's own names, so a name found there can be searched for.
- The notes describe what the code does. The plugin has not yet been run inside Studio (see Status in the repo's `README.md`), so nothing here about the Studio side is an observation.
- A term of art is defined once, below, and linked from its first use in each file.

## Terms

### The project and its files

#### project

The parsed project file (`project.rs` `Project`): its `name` (the folder's name when missing or empty), the canonical path of the `file`, its `folder`, the root `tree` of [nodes](#node), `emit_legacy_scripts` (true unless the file says otherwise), the ignore globs, and the warnings collected while parsing.

#### node

One object in the project file's `tree` (`project.rs` `Node`): `$className`, `$path` (made absolute), `$properties`, `$attributes`, `$ignoreUnknownInstances`, and its child nodes in file order.

#### project key

The FNV-1a 64-bit hash of the canonical project file path (`Project::key`). It picks the port the [endpoint](#endpoint) tries first, names the folder of the [cached place](#cached-place), and is what the plugin reconnects by.

#### inferred class

The class a [node](#node) takes from its own name when it has no `$className`: under `DataModel`, a name the reflection database tags as a service; under `StarterPlayer`, `StarterPlayerScripts` or `StarterCharacterScripts`. Only a node without `$path`, or whose `$path` is a plain directory, can get one (`files/read.rs` `inferred`).

#### view

One of the things kept in step with the [tree](#tree): the [files view](#files-view) and each [window](#window). A view proposes [patches](#patch) to the [core](#core) and is told what was [applied](#applied). Views never call each other; the serve loop passes results between them. Unrelated to `widget.View`, the table of status fields the plugin's window is shown.

#### files view

`Files` (`files.rs`): everything the CLI remembers about the disk. `sources` maps each [id](#id) to its [source](#source), `by_path` maps back, `seen` is described under [seen](#seen), `in_step_at` holds for each id the [revision](#revision) at which its files last agreed with the tree, and beside those sit the `$path`s the project names, the write [queue](#queue), the [links](#link) and the [lost](#lost) properties.

#### source

`forms::Source { form, path, init }`: where one instance lives on disk. Only an instance with files of its own has one; the instances inside a model file do not, and are reached through the nearest ancestor that has one.

#### form

How an instance is stored (`forms::Form`): `Project` (declared in the project file, no file of its own), `Directory`, `Script(kind)`, or `Model`.

#### nested

A source whose `init` is set: the instance is a folder holding an [init file](#init-file). The source's `path` is the folder, and `init` is that file's name. A source read from disk names the file found there (`init.lua` stays `init.lua`); a source the [layout](#layout) produces names it `init` plus the form's own ending (`Form::init`), which for a script is always a `.luau` one.

#### kind

What a file's name says the file is (`forms::Kind`): `Script(script kind)`, `Model` or `Meta`. Decided by its [ending](#ending). Not the same as [form](#form), which belongs to an instance.

#### ending

The suffix of a file name that decides its [kind](#kind). `forms::named` tries the 15 entries of `ENDINGS` in order, longest rules first (`.server.luau` before `.luau`), and takes the first that leaves a non-empty [stem](#stem).

#### init file

A file whose [stem](#stem) is `init` and whose [kind](#kind) is a script or a model. It turns the folder holding it into that instance; the folder's other entries become the instance's children. Two in one folder is an error.

#### stem

A file name without its [ending](#ending); for a [nested](#nested) instance, the folder's name. Reading takes the instance's name from the stem unless a [meta file](#meta-file) gives a `name`. Writing goes the other way: `names::stem` turns a name into a stem every filesystem accepts.

#### meta file

`<stem>.meta.json` beside a script, or `init.meta.json` inside a folder. Fields: `className` (only for a folder with no init file), `name`, `properties`, `attributes`, `ignoreUnknownInstances`. A meta file beside a `.rbxm` is not read.

#### pinned

`Files::is_pinned`: the instance's [source](#source) has the `Project` form, or its path is a `$path` in the project file. A pinned instance keeps its recorded form and path when files are written, and Studio may not remove, move or rename it.

#### open node

An [id](#id) in `Tree.open`. A project node without `$path` is open unless it says `"$ignoreUnknownInstances": false`; a `$path` node or a meta file makes its instance open only with `true`. Under an open node the first sync leaves Studio's extra instances alone instead of destroying them, and the files take no new children from Studio.

#### entry

A path whose reading produces one instance and everything below it: a script file, a model file, or a directory. `Files::entry_of` maps a changed path to the entry that must be reread, and `Reader::at` reads it. Not a [journal entry](#journal-entry).

#### seen

`Files.seen`: path to the hash of the bytes tether last read from or wrote to that path. It is tether's test of ownership: a watcher report whose hash is unchanged is dropped (see [echo](#echo)), only seen paths are ever deleted, and an existing file that is not seen is never overwritten.

#### echo

A write reported back to the one who made it. On the CLI, the watcher reporting a file tether just wrote, recognised through [seen](#seen). In the plugin, an engine signal for a write the plugin itself made, recognised through an [expectation](#expectation) or the parent recorded in the [binding](#binding).

#### described

`read::Described`: the result of reading an [entry](#entry) or a [node](#node) before ids exist. It holds the `root` as an instance builder, the [sources](#source) keyed by [referent](#referent), the [unknown properties](#unknown-properties), the open marks, the [lost](#lost) properties, and the hashes to record as [seen](#seen).

#### arriving

`files::Arriving`: the [sources](#source) and [links](#link) of instances a [change](#change) adds, keyed by [referent](#referent) because the instances have no [id](#id) until the patch is accepted. `Files::settled` turns them into records by id.

#### change

`files::Change { base, patch, fragment, arriving }`: what the files view proposes after reading. The first read gives one whose patch adds the whole project; each reread gives one for its [entry](#entry). Not the [change message](#change-message) a window sends.

#### covering

`watch::covering`: a list of paths, sorted and de-duplicated, with every path inside another kept path dropped. It gives the folders to watch and the entries to reread.

#### batch

The sorted, de-duplicated list of paths the watcher thread reports at once. A batch closes 30 ms after the last path (`QUIET_FOR`) or 250 ms after the first (`LONGEST_BATCH`), whichever comes sooner (`files/watch.rs`).

#### link

A reference between instances that live in different files, stored as attributes: `Rojo_Id` on the target, `Rojo_Target_<Property>` on the instance that points. Reading turns the pair back into a reference and removes the attributes (`links::resolved`); writing adds them (`links::mark`, `links::point`). The id tether gives a new link is the target's tree [referent](#referent) as text.

### Model files

#### lost

`binary::Lost { class, property, why }`: a property a model file holds that the reader could not decode. `why` is `UnknownType(type id)` for a value type the reader does not know, or `Refused` for a property that had to be [stripped](#stripped). `Files.lost` pairs each with its file.

#### unknown properties

For one instance, the names of properties that exist in its file or in Studio but could not be read. Kept as `Tree.unknown` by [id](#id) and `Fragment.unknown` by [referent](#referent). They are never compared and never set by an update, so they cannot by themselves cause a write.

#### forgotten

A property rbx-binary refused once because its saved type did not match the reflection database. `binary.rs` removes it from a private copy of the database, after which a file's value is kept in the type it was saved as. The list lasts for the process.

#### stripped

A property still refused after being [forgotten](#forgotten). Its property chunk is cut out of the bytes before they are deserialized, and it is recorded as [lost](#lost) with `Refused`. The list lasts for the process and is applied to every later read.

#### in-place patch

`binary::patch::patched(original, edits)`: replaces only the property chunks whose values were edited and keeps every other chunk byte for byte. Used only for a model file that holds [unknown properties](#unknown-properties), where a full rewrite would drop them.

### The tree

#### core

`Core { tree, journal, authority }` (`core.rs`): the one owner of the instances. Every change, from any [origin](#origin), goes through `Core::accept`.

#### tree

`core::tree::Tree`: an rbx-dom `WeakDom` whose root is the [holder](#holder), with maps between [ids](#id) and [referents](#referent), the [unknown properties](#unknown-properties) by id, the set of [open](#open-node) ids, and the next id to give out.

#### instance

One Roblox instance in the tree or in a [fragment](#fragment): a name, a class, properties and children (rbx-dom's `Instance`).

#### id

A `u64` the tree gives an instance when it is added (`Tree::add`). Ids count up from 1, parent before children and depth first, so an added subtree holds consecutive ids. An id is never reused, and a move keeps it.

#### holder

The `Folder` at the root of the tree's dom, with id `HOLDER` = 0. It is never returned as an instance; the project's root is its first child. Every [fragment](#fragment) has its own holder, whose children are the subtrees to add.

#### referent

rbx-dom's `Ref`, the identity of an instance inside one dom. A referent survives the move from a [fragment](#fragment) into the tree, which is how instances a patch adds are matched to their new [ids](#id) afterwards.

#### fragment

`Fragment { dom, unknown, open }`: the instances a [patch](#patch) adds, as a dom under its own [holder](#holder), with their [unknown properties](#unknown-properties) and open marks keyed by [referent](#referent).

#### patch

`Patch { added, moved, removed, updated }`: a proposed change to the tree. `added` names a parent [id](#id) and a root in the [fragment](#fragment). `moved` names an id and its new parent, which may itself be one of the added roots. `removed` is a list of ids. `updated` names an id with a new name, property values to set or clear, and replacements for its [unknown properties](#unknown-properties) and open mark.

#### applied

`Applied { added, moved, removed, updated }`: what `Tree::apply` really changed. `added` holds the root ids, `moved` each id with its old and new parent, `removed` each root with its parent and every id that left with it, `updated` each id with its old name if it was renamed and the properties whose values differ from before.

#### accepted

`Accepted { revision, applied, rejected }`: the result of `Core::accept`. `revision` is set only when something was [applied](#applied).

#### rejected

`Rejected::{Set, Rename, Removal, Move, Missing}`: one step of a patch that did not happen. The [origin](#origin) is expected to put its side back. `Move` is produced only by [fitted](#fitted), the rest by `Core::accept`.

#### revision

A `u64` that starts at 0 and goes up by one each time the [journal](#journal) records an accept that changed something.

#### journal

`Journal` (`core/journal.rs`): the last 16,384 [journal entries](#journal-entry) and the current [revision](#revision). `Core::accept` consults it to find what other origins changed since a patch's [base](#base).

#### journal entry

`Entry { revision, origin, applied }`: one accept that changed something. Not a files [entry](#entry).

#### base

The [revision](#revision) a [patch](#patch) was written against. A conflict is a [journal entry](#journal-entry) from another [origin](#origin) with a later revision that touched the same thing. A base older than the oldest kept entry conflicts with everything.

#### origin

`Origin::Files` or `Origin::Client(number)`: who proposed a patch. Each [window](#window) is its own origin. An origin's own journal entries never conflict with it, and are not sent back to it.

#### authority

`Authority::Studio` or `Authority::Files`, from `--auth`. A patch from the side with authority skips the conflict checks on updates and removals (`Core::wins`); every window counts as the Studio side. It also decides a two-way first sync.

#### difference

`compare::Difference { pairs, missing, extra, differing }`: the result of comparing part of the tree with a [fragment](#fragment). `missing` are tree ids with no counterpart, `extra` are fragment subtrees the tree lacks, `differing` are [pairs](#pair) whose name or properties differ. `toward_tree` turns it into a [patch](#patch).

#### pair

`Pair { id, node }`: a tree [id](#id) and a fragment node taken to be the same instance. Siblings are paired by name and class, in order of appearance.

### Writing files

#### queue

`write::Queue`: what `Files::reflect` marks for rewriting between one write and the next. It holds the [whole anchors](#whole-anchor), the [alone owners](#alone-owner), the [touched](#touched) owners, renamed instances, owners whose file gained or lost instances, the property edits by owner, the [doomed](#doomed) sources, and the times of the first and last mark.

#### whole anchor

An id in `Queue.whole`: the topmost instance whose [form](#form) may change because of an edit below it, so its whole subtree is laid out again. `Files::anchor` climbs from the edited instance until it reaches a [pinned](#pinned) instance, the root, or an instance whose parent is stored as a directory or declared in the project file. Not a [wire anchor](#wire-anchor).

#### alone owner

An id in `Queue.alone`: an instance whose own files are rewritten without laying out its subtree again. Property edits mark the nearest ancestor that has a [source](#source).

#### touched

`Queue.touched`: owners whose contents changed. When a subtree is laid out again, an instance that keeps the same file is rewritten only if it is touched.

#### doomed

`Queue.doomed`: the [sources](#source) of removed or moved instances. Their paths are deleted at the next write unless that write places something there.

#### layout

`layout::Layout`: the rules that decide each instance's [form](#form), path and [stem](#stem) from the tree, the recorded sources, the project's `$path`s and the renames. `standing` lays out a [whole anchor](#whole-anchor)'s subtree; `alone` gives one instance's own source.

#### placed

`layout::Placed { id, source }`: one instance and the [source](#source) the [layout](#layout) has just given it.

#### fitted

`Fitted { rejected, notes }`, from `Files::fitted`: what was taken out of a window's patch because the files cannot hold it. That is additions under a parent that takes no children, removals, moves and renames of [pinned](#pinned) instances, and property sets on instances declared in the project file.

#### at stake

`AtStake { deleted, overwritten }`, from `Files::at_stake`: the files a Studio-wins first sync would delete and the model files it would rewrite. The lists shown before the terminal asks `Go ahead? [y/N]`.

### The server and the wire

#### endpoint

The HTTP server on `127.0.0.1` (`server/endpoint.rs`). Its port is the first free one of the 16 from 34900, starting at `34900 + key % 16`. It answers `GET /hello` and upgrades `GET /socket`, and refuses any request with an `Origin` or with a `Host` that is not this machine and port.

#### hello

Two things. The `/hello` answer is the JSON the [endpoint](#endpoint) gives a [sweep](#sweep): `{ tether, protocol, project, key, launch }`. The `hello` message is the first [frame](#frame) a plugin sends on its [socket](#socket): `{ protocol, launch, place }`.

#### sweep

The plugin asking `GET /hello` on all 16 ports at once and keeping the answers that are tether's, sorted by port (`Bridge.sweep`). Repeated every 3 seconds while not connected.

#### socket

The WebSocket on `/socket` (`server/socket.rs`). A reader thread turns its messages into [events](#event); a writer thread drains the [outbox](#outbox). A message may be at most 256 MiB.

#### event

What reaches the serve loop's one inbox. From a connection thread: `Opened { client, outbox }`, `Message { client, bytes }` or `Closed { client }`. From the watcher: a [batch](#batch) of paths.

#### outbox

The channel whose messages a [socket](#socket)'s writer thread sends. The [client](#client) holds the only sender, so dropping the client closes the socket once what is queued has gone out.

#### frame

One message on the socket: a 4-byte little-endian length, a [header](#header) of that length, then the [payload](#payload) (`wire.rs`, `Frame.luau`). Not a WebSocket frame.

#### header

The JSON object at the start of a [frame](#frame). Its `type` names the message; the other fields are that message's.

#### payload

The bytes after the [header](#header): instances in Roblox's binary model format, which the header's fields refer to by position. Empty when the message carries no instances.

#### client

`server::client::Client`: the CLI's half of one [window](#window). It holds the connection number, the [outbox](#outbox), the [state](#state), and what it asked the window to walk. Its [origin](#origin) is `Origin::Client(number)`.

#### window

One Studio place whose plugin holds a [socket](#socket) to `serve`.

#### session

In the CLI, `commands::serve::Session`: everything the serve loop owns, which is the project, the [core](#core), the [files view](#files-view), the [clients](#client), the [built](#built) place, the [mode](#mode) and the kept sourcemap. The plugin's `Session.luau` is the other end's lifecycle, and `welcome.session` is only the connection number.

#### state

`Client.state`: `Greeting` (nothing heard yet), `Walking` (asked for shapes), `Uploading` (asked for bytes) or `Live`.

#### setting

`Setting { project, mode, authority, built, another_is_live }`: what the serve loop tells a [client](#client) about the session with each message it hands over.

#### mode

`Mode::TwoWay`, `Files` or `Studio`, from `--mode`. `Studio` does not start the file watcher. `Files` makes the CLI drop [change messages](#change-message) and the plugin not arm [capture](#capture). `Files` and `Studio` also decide the first sync's winner themselves.

#### notice

`{ type: "notice", level, text }`: a line for the plugin's window, level `warn` or `error`. The window keeps the latest 20. An `error` also stops the plugin from reconnecting by itself.

### The first sync

#### welcome

The CLI's answer to the `hello` message: `{ protocol, project, session, mode, refs }`, where `refs` maps each class to its reference properties, so the plugin knows which properties to send as ids.

#### pull

The CLI asking a window to walk its place: the [wire anchors](#wire-anchor) to walk under, and `bytes`, which says whether to upload the instances or only their [shapes](#shape).

#### wire anchor

`wire::Anchor { id, path, open, names }`: an instance that is [fixed in place](#fixed-in-place), named to the plugin by its path of names and classes from the place's root. The plugin binds it during `pull` and walks its [loose children](#loose-child). The plugin never removes, moves or copies one. Not a [whole anchor](#whole-anchor).

#### fixed in place

A class that is a service, or `DataModel`, `StarterPlayerScripts` or `StarterCharacterScripts` (`reflection::is_fixed_in_place`). Such an instance exists once, where the engine puts it, so it is matched by path and never created, replaced or destroyed.

#### loose child

A child of a [wire anchor](#wire-anchor) that is not itself [fixed in place](#fixed-in-place). Loose children and everything below them are what a first sync walks, uploads and pairs.

#### walked

`Walked { anchors, paired, left_alone }`: what the CLI keeps of a window's upload until the patch is accepted. For each anchor it holds the fragment nodes in walk order, with which nodes were [paired](#pair) with which ids and which are to be left alone.

#### shape

For one walked root, the number of kept children of each instance, in depth-first walk order (`Walk.of`). Two subtrees with the same shape can be matched instance for instance by position.

#### proposal

`Proposal { base, patch, fragment, receipt }`: a window's upload or [change message](#change-message), turned into something the [core](#core) can accept.

#### receipt

What `Client::settled` needs to answer its window once the proposal has been accepted: `Receipt::First(Walked)` for a first sync, `Receipt::Live(Proposed { seq, ids })` for a change.

#### bind

`{ type: "bind", revision, anchors: [{ id, roots }] }`: for every instance the window walked, by position, its [id](#id) or a sentinel ([destroy](#destroy), [leave alone](#leave-alone)), packed as [runs](#runs). After it the window is live.

#### runs

A list of ids packed as `[start, count, start, count, ...]` (`wire::runs`, `Runs.expand`). A positive start counts up for `count` ids; a start of 0 or -1 repeats.

#### destroy

The sentinel `0` in a [bind](#bind): the plugin destroys that instance. Sent for Studio instances the tree does not have when files win.

#### leave alone

The sentinel `-1` in a [bind](#bind): the plugin neither binds nor destroys that instance, and ignores it from then on. Sent for extras under an [open node](#open-node), and for anything unplaced when Studio wins.

#### launch key

A string unique to one `serve --open` run. It is written as the `TetherLaunch` attribute on `ServerStorage` in the [built](#built) place only, announced in the `/hello` answer, and sent back in the `hello` message, so the window tether just opened connects by itself and is recognised.

#### built

`Built { key, revision, claimed }`: the place `--open` wrote, the [revision](#revision) it was built from, and whether a window has claimed its [launch key](#launch-key). A window that claims it is bound by [shape](#shape), without uploading.

#### cached place

Where `--open` writes the place: `<cache>/<project key as 16 hex digits>/<project name>.rbxl`. `<cache>` is `~/Library/Caches/tether` on macOS and `%LOCALAPPDATA%\tether\cache` on Windows (`studio::cached_place`).

#### lock file

`<place>.lock` beside a place file. `studio::holds_open` reads the first number in it as a process id; if that process is running, Studio is taken to have the place open and `--open` does not open it again. The file's format is an assumption.

### In Studio

#### binding

`Binding.luau`: the plugin's map between [ids](#id) and Studio instances, with each bound instance's parent id as last agreed with the CLI and the set of instances to [leave alone](#leave-alone).

#### never synced

What `NeverSynced.is` excludes on the Studio side: an instance with `Archivable` off, `Terrain`, `StarterPlayerScripts`, `StarterCharacterScripts`, and `Workspace.CurrentCamera`. A never-synced instance is not walked, uploaded or captured.

#### capture

`Capture.luau`: the plugin's recording of edits made in Studio. Engine signals fill sets of changed, new and departed instances, and a flush every 0.2 s turns them into at most one [change message](#change-message).

#### copy

A childless copy of one changed instance, made with `Instance.fromExisting` and then given its `Source`, attributes and tags by hand. Copies are the [payload](#payload) of a [change message](#change-message); references travel beside them as ids.

#### provisional id

A negative id the plugin gives a new instance until the CLI answers. The [settled](#settled) message replaces it with the real id, or with 0 when the instance was not taken.

#### change message

`{ type: "change", base, seq, removed, moved, copies }`: one flush of [capture](#capture). `copies` lists, for each instance in the payload, its id (or [provisional id](#provisional-id)), its parent if it is new or moved, and its references. Not a files [change](#change).

#### settled

The step after an accept in which each party learns the outcome. `Files::settled` records sources and links by id. `Client::settled` answers its window: after a first sync with [bind](#bind), after a change with the `settled` message `{ seq, ids }`, which pairs each [provisional id](#provisional-id) with its real id or 0, followed by a patch that puts back whatever was [rejected](#rejected).

#### expectation

A value the plugin is about to write, recorded by `Expect.wrote(instance, property, value)`. When the engine reports that property changing, `Expect.explains` consumes the record and says whether the reported value is the one written, so the plugin's own writes are not captured as edits.

#### scheduler

`Scheduler.luau`: `breathe` yields for a frame once more than 0.004 s of work has passed since `begin` or the last yield, so applying a large patch does not freeze Studio.

#### carrier

An extra top-level instance in a patch's [payload](#payload): a copy of the tree's instance holding the properties that cannot be sent as JSON values. The plugin copies the listed properties from it, or swaps it in for the old instance when the update says `replace`.

#### generation

A counter in the plugin that goes up each time a connection is left or closed. A callback acts only while the generation it captured is still current, so a dead connection's late callbacks do nothing. `Capture.luau` has its own counter of the same name for its flush loop.

### Outputs

#### sourcemap

The JSON `luau-lsp` reads to map files to instances: nested `{ name, className, filePaths?, children? }`. Paths are relative to the project folder and come from `Files::paths` (`sourcemap.rs`).

#### packed plugin

`plugin/` turned into one binary model by `cli/build.rs` with `pack::packed`, written to the build's output folder as `Tether.rbxm` and embedded in the binary. `tether plugin install` writes those bytes out.

#### plugins folder

Where Studio loads local plugins from: `~/Documents/Roblox/Plugins` on macOS, `%LOCALAPPDATA%\Roblox\Plugins` on Windows (`studio::plugins_folder`). Any other system is an error.
