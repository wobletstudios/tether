# `tether serve`

`tether serve` keeps a [project](README.md#project)'s files and every connected Studio [window](README.md#window) in step until the process is stopped. One thread owns the [core](README.md#core) and the [files view](README.md#files-view); the file watcher and every [socket](README.md#socket) only post [events](README.md#event) to it. What it leaves behind: the files as last written, the [sourcemap](README.md#sourcemap) file when `--sourcemap` is given, and the [cached place](README.md#cached-place) when `--open` is given.

## In and out

| | |
| --- | --- |
| Arguments | `--project FILE`, `--mode MODE`, `--auth SIDE`, `--open`, `--sourcemap FILE`, `--yes` (see step 2) |
| Reads | The project file and every file it names, once at start-up. File-system events under the watched roots. HTTP requests and WebSocket messages on `127.0.0.1`, one port in 34900–34915. Standard input, only to ask the first-sync question. |
| Writes | Project files (queued writes and deletions), the sourcemap file, the cached place, messages to each window, lines on stdout and stderr. |
| Ends | Never on its own. Ctrl+C ends the process. A failure during start-up prints `error: <problem>` on stderr and exits with `ExitCode::FAILURE`. |

Lines `serve` itself prints (the first-sync lines are in [serve-first-sync.md](serve-first-sync.md#the-confirmation-in-the-terminal); loading warnings are in [reading-the-project.md](reading-the-project.md)):

| Stream | Text | When |
| --- | --- | --- |
| stdout | `Serving {name} on port {port} ({mode} sync). Press Ctrl+C to stop.` | The endpoint is listening. `{mode}` is `two-way`, `files` or `studio`. |
| stdout | `Studio already has {place} open, so it was left as it is.` | `--open`, and the cached place is held open. |
| stdout | `The Studio plugin is not installed. Run `tether plugin install`, then restart Studio.` | `--open`, and `Tether.rbxm` is not in the [plugins folder](README.md#plugins-folder). Serving goes on. |
| stdout | `Opened {place} in Studio.` | `--open` started Studio. |
| stdout | `Studio connected.` | A window became live. |
| stdout | `Studio disconnected.` | A live window's socket closed. |
| stderr | `warn: {note}` | A note from reading or writing files; also sent to every live window as a [notice](README.md#notice). |
| stderr | `error: Studio: {problem}` | A window's message could not be handled; that window is dropped. |
| stderr | `warning: {problem}` | The sourcemap file could not be written. |

## Walkthrough

1. **`main::main`** (`main.rs`) collects the words after the program name and calls `arguments::parse`. `Command::Serve(serve)` goes to `commands::serve::serve`. An `Err` from either prints `error: {problem}` on stderr and returns `ExitCode::FAILURE`; a parse error has the whole help text appended.

2. **`arguments::parse`** (`arguments.rs`) reads the options in any order. A repeated option keeps its last value.

   ```text
   parse(["serve", rest...]):
       allowed = --project --mode --auth --open --sourcemap --yes
       for option in rest:
           if option not in allowed: fail "`{option}` is not an option of `tether serve`"
           --project, --mode, --auth, --sourcemap take the next word; none left: fail "`{option}` needs a value"
           --open, --yes are flags
       project   = given or "default.project.json"        # Project::load turns a folder into FOLDER/default.project.json
       mode      = none | "two-way" -> Mode::TwoWay
                   "files"          -> Mode::Files
                   "studio"         -> Mode::Studio
                   other            -> fail "`--mode {other}` is not a mode; use two-way, files or studio"
       authority = none | "studio"  -> Authority::Studio
                   "files"          -> Authority::Files
                   other            -> fail "`--auth {other}` is not a side; use studio or files"
       return Serve { project, mode, authority, open, sourcemap, yes }
   ```

   `authority` is the [authority](README.md#authority) the core is built with. `mode` and `authority` both decide the first sync; see [serve-first-sync.md](serve-first-sync.md#which-side-wins).

3. **`commands::serve::serve`** (`commands/serve.rs`) starts everything in this order. The watcher starts before `--open` builds the place, and its events wait in the channel until the loop runs, so a save made after the build is journaled after `Built.revision` and reaches the window that claims the place. The endpoint starts after Studio is launched; the plugin sweeps for servers every three seconds, so it finds the port once it listens.

   ```text
   serve(arguments):
       project = loaded(arguments.project)                    # reading-the-project.md; prints the project's warnings
       if not project.is_a_place():                           # the tree's $className is not "DataModel"
           fail "`tether serve` needs a project whose tree is a place (`\"$className\": \"DataModel\"`)"
       { core, files } = read(project, arguments.authority)   # reading-the-project.md
       warn_of_what_was_lost(project, files)                  # reading-the-project.md

       (report, inbox) = channel of Happened
       _watch = if mode == Studio: none
                else watch::start(files.watched(), paths -> report.send(Happened::Files(paths)))
       built  = if arguments.open: opened(project, core)      # step 4; may be none
       endpoint = endpoint::start(
           Identity { project: project.name, key: project.key(), launch: built?.key },
           event -> report.send(Happened::Studio(event)))      # step 5
       print "Serving {name} on port {endpoint.port} ({mode.name()} sync). Press Ctrl+C to stop."

       session = Session { project, core, files, clients: {}, built, mode,
                           agrees_to_everything: arguments.yes,
                           sourcemap: arguments.sourcemap.map(Kept::at) }
       session.keep_the_sourcemap()                           # writes it once before any event
       loop                                                   # step 6
   ```

   `files.watched()` is the project file plus the path of every [source](README.md#source) whose [form](README.md#form) is not `Project`, reduced by `watch::covering` to the paths no other listed path contains. Directories are watched recursively. The roots are fixed here; `files_changed` never adds one. `watch::start` gathers raw events (ignoring access events) into batches: a batch closes after 30 ms without a new path or 250 ms after its first path, and is sorted and de-duplicated before it is posted. Any error from `watch::start` ends start-up.

4. **`commands::serve::opened`** builds the place with a [launch key](README.md#launch-key) and opens it in Studio, so that the window it opens connects by itself and can skip the upload ([binding by shape](serve-first-sync.md#binding-by-shape)).

   ```text
   opened(project, core):
       place = studio::cached_place(project.key(), project.name)
       if studio::holds_open(place):
           print "Studio already has {place} open, so it was left as it is."
           return none                                     # no launch key: the window there reconnects by project key
       key = "{process id as hex}-{nanoseconds since the Unix epoch as hex}"
       written(place, place::built_to_launch(core.tree, key))   # creates the folder; an existing file is replaced
       if not exists(studio::plugins_folder() / "Tether.rbxm"):
           print "The Studio plugin is not installed. Run `tether plugin install`, then restart Studio."
       studio::open(place)
       print "Opened {place} in Studio."
       return Built { key, revision: core.journal.revision(), claimed: false }
   ```

   - **Where the place goes.** `studio::cached_place` is `{cache}/{project key as 16 lower-case hex digits}/{stem of the project name}.rbxl`, where `{cache}` is `$HOME/Library/Caches/tether` on macOS, `%LOCALAPPDATA%\tether\cache` on Windows, and `$XDG_CACHE_HOME/tether` (else `$HOME/.cache/tether`) elsewhere. The [project key](README.md#project-key) keeps two projects with the same name apart. The [stem](README.md#stem) is `files::names::stem`, which replaces characters an operating system refuses.
   - **When opening is skipped.** `studio::holds_open` reads the [lock file](README.md#lock-file) `{place}.lock` beside the place. It holds the place open when the file exists, its first run of decimal digits is a non-zero number, and a process with that number is running (`ps -p {pid}` succeeds; on Windows, `tasklist /NH /FO CSV /FI "PID eq {pid}"` lists `"{pid}"`). Rewriting a place Studio has open would fight Studio's own copy, so `opened` returns without a [built](README.md#built) place.
   - **The launch key.** `place::built_to_launch` (`place.rs`) clones the [tree](README.md#tree) root's children into a new `DataModel`, finds the first `ServerStorage` among them or adds one, and sets the attribute `TetherLaunch` to the key in its `Attributes`, keeping any attributes already there. It writes the result compressed. The tree itself never holds the attribute. The plugin reads it back in `Session.start` ([serve-first-sync.md](serve-first-sync.md#walkthrough), step 1).
   - **How Studio is found and started.** `studio::open` looks for Studio at `/Applications/RobloxStudio.app/Contents/MacOS/RobloxStudio` on macOS (`Roblox Studio is not at …` if it is not a file) and, on Windows, at `RobloxStudioBeta.exe` in the most recently modified folder under `%LOCALAPPDATA%\Roblox\Versions` that holds one (`Roblox Studio is in no folder under {versions}`). Elsewhere it fails with `Roblox Studio does not run on this system`; on such a system `studio::plugins_folder` has already failed with the same text. It spawns `{studio} --task EditFile --localPlaceFile {place}` with standard input, output and error closed, and does not wait for it.
   - `Built.revision` is the [revision](README.md#revision) the place was built from; the window that claims the key is later sent every [journal entry](README.md#journal-entry) after it. Any error in `opened` ends start-up, possibly after the place was written.

5. **`server::endpoint::start`** (`server/endpoint.rs`) binds a port and starts the thread that accepts connections. See [The endpoint](#the-endpoint).

6. **The loop** in `serve` waits for the next event or for the next file write to fall due, whichever comes first, and then always runs the two upkeep steps.

   ```text
   loop:
       wait = session.files.next_write() - now, or IDLE (3600 s) when nothing is queued
       match inbox.recv_timeout(wait):
           Happened::Files(paths)  -> session.files_changed(paths)
           Happened::Studio(event) -> session.studio(event)
           timeout                 -> nothing
           disconnected            -> fail "tether stopped listening"
       session.write_what_is_due()
       session.keep_the_sourcemap()
   ```

   Every event is handled to the end before the next is taken, so nothing else in `serve` touches the tree concurrently. The one place the loop blocks on something other than the channel is the first-sync question in the terminal ([serve-first-sync.md](serve-first-sync.md#the-confirmation-in-the-terminal)): while it waits for an answer, no file event, window message or write is handled.

## The endpoint

The endpoint is the HTTP server the plugin finds and talks to. It answers only on the loopback address and only to requests that cannot have come from a web page.

### Choosing a port

```text
start(identity, report):
    preferred = identity.key % 16
    for offset in 0..16:
        port = 34900 + (preferred + offset) % 16
        if TcpListener::bind(127.0.0.1:port) succeeds: use it
    none free: fail "every port from 34900 to 34915 is taken; is tether already serving 16 projects?"
```

Starting from the project key's slot means a project usually gets the same port on every run, and two projects usually get different ones. The plugin does not rely on either: it sweeps all sixteen.

### Threads

| Thread | Started by | Does |
| --- | --- | --- |
| Accept | `endpoint::start` | Numbers every accepted TCP connection 1, 2, 3, … (a `u32`) and spawns a connection thread for it. Accept errors are skipped. `/hello` requests use numbers too, so the [client](README.md#client) numbers of windows are not consecutive. |
| Connection (reader) | the accept thread | `endpoint::answer`: reads the request head, answers it, and for `/socket` becomes the reader of that socket. |
| Writer | `endpoint::converse` | Writes each message from the socket's [outbox](README.md#outbox) as one WebSocket message; ends when the outbox closes or a write fails, then shuts the TCP stream down both ways. |

### Answering a request

```text
answer(stream, port, hello, client, report):
    stream.read_timeout = 5 s                               # HEAD_MUST_ARRIVE_WITHIN
    request = head(stream)                                  # reads at most 16 KiB (LONGEST_REQUEST_HEAD)
    none -> 400 "not a request"
    if not is_from_this_machine(request, port) -> 403 "tether answers only its own plugin"
    match (method, path):
        ("GET", "/hello")  -> 200 application/json, the hello text
        ("GET", "/socket") -> no Sec-WebSocket-Key: 400 "not a socket request"
                              else: 101 Switching Protocols, read timeout off, converse(stream, client, report)
        anything else      -> 404 "nothing here"
```

- `head` takes the request line `METHOD PATH HTTP/…` (the query string is cut off the path) and, from the header lines, only `Host`, `Origin` and `Sec-WebSocket-Key` (names compared case-insensitively). A line without `:`, a missing request line, end of stream before the blank line, or a timeout gives no request.
- `is_from_this_machine` requires `Host` to equal `127.0.0.1:{port}` or `localhost:{port}` (case-insensitively) and no `Origin` header at all. A browser adds `Origin` to a page's requests, and a page that rebinds its own domain to `127.0.0.1` still sends its own name as `Host`; either way the request is refused.
- Every non-upgrade answer carries `Content-Type`, `Content-Length` and `Connection: close`, and the stream is dropped after it.
- The upgrade checks only the method, the path and the presence of `Sec-WebSocket-Key`. `Sec-WebSocket-Accept` is `socket::accept_key(key)`: base64 of SHA-1 of the key followed by `258EAFA5-E914-47DA-95CA-C5AB0DC85B11`.

### What `/hello` answers

The [hello](README.md#hello) text is built once in `endpoint::start` and is the same for every request:

```text
{ "tether": "<crate version>", "protocol": 1, "project": "<project name>",
  "key": "<project key, 16 lower-case hex digits>", "launch": "<launch key>" or null }
```

The plugin uses it to list servers and to decide whether to connect by itself ([serve-first-sync.md](serve-first-sync.md#walkthrough), step 2).

### The socket

```text
converse(stream, client, report):
    (outbox, outgoing) = channel of byte strings
    spawn writer: for message in outgoing: socket::write_message(message) or stop
                  shutdown the stream
    report(Event::Opened { client, outbox })
    while socket::read_message(stream) gives Some(bytes):
        report(Event::Message { client, bytes })
    report(Event::Closed { client })
```

`socket::read_message` (`server/socket.rs`) joins WebSocket frames into one message: text, binary and continuation frames all append their payload (text is taken as raw bytes), and the message ends at a frame with the final bit. A ping is answered with a pong carrying the same payload. A close frame is answered with an empty close frame and ends the messages. Other opcodes are ignored. Masked frames are unmasked; unmasked frames are accepted too. A frame or message longer than 256 MiB (`LARGEST_MESSAGE`), a stream that ends inside a frame, or any read error ends the reader with an error, which `converse` treats like a close. `socket::write_message` always sends one unmasked binary frame with the final bit set, with a 7-bit, 16-bit or 64-bit length as the size needs.

Each message in either direction is one [frame](README.md#frame) of the wire format (`wire.rs`): a 4-byte little-endian length, that many bytes of JSON [header](README.md#header), then the [payload](README.md#payload) bytes.

A socket closes from the CLI's side when its `Client` is dropped from `Session.clients`: dropping the client drops the outbox's only sender, the writer drains what was already queued, then shuts the stream down, and the reader's next read fails, which posts `Event::Closed`. Removing a client is therefore enough to disconnect its window, after any [notice](README.md#notice) sent just before.

## The session

The [session](README.md#session), `Session` (`commands/serve.rs`), is everything the loop owns between events.

| Field | Meaning |
| --- | --- |
| `project` | The loaded project. |
| `core` | The tree, the [journal](README.md#journal) and the authority. |
| `files` | The files view: what each file holds, the write [queue](README.md#queue). |
| `clients` | One `Client` per open socket, keyed by its connection number. See [serve-first-sync.md](serve-first-sync.md#state-when-live) for what a client holds. |
| `built` | The place `--open` built: its launch key, the revision it was built from, and whether a window has claimed it. `None` without `--open` or when opening was skipped. |
| `mode` | `--mode`. |
| `agrees_to_everything` | `--yes`. |
| `sourcemap` | `Kept { path, text, is_stale }` when `--sourcemap` was given. |

### Events and where they are handled

| Event | Handled in | What happens here | Continues in |
| --- | --- | --- | --- |
| `Happened::Files(paths)` | `Session::files_changed` | See [Files changed](#files-changed). | [serve-files-to-studio.md](serve-files-to-studio.md) |
| `Event::Opened { client, outbox }` | `Session::studio` | `clients.insert(client, Client::new(client, outbox))`; the client starts in [state](README.md#state) `Greeting`. | [serve-first-sync.md](serve-first-sync.md) |
| `Event::Message { client, bytes }` | `Session::heard` | See [A message from a window](#a-message-from-a-window). | by message type, below |
| `Event::Closed { client }` | `Session::studio` | See [A window leaving](#a-window-leaving). | |
| timeout | the loop | Nothing beyond the two upkeep steps. | |
| channel disconnected | the loop | `serve` returns `Err("tether stopped listening")`. | |

### Files changed

```text
files_changed(paths):
    changes = files.changed(paths, core.tree, core.journal.revision())
    for note in changes.notes: say("warn", note)
    for change in changes.changes:
        accepted = core.accept(Origin::Files, change.base, change.patch, change.fragment)
        files.settled(core.tree, change.arriving, accepted.applied, core.journal.revision())
        files.restore(core.tree, accepted.rejected, now)     # queues the losing files to be written back
        forward(accepted.applied)
```

How a saved file becomes a [change](README.md#change), and how the [patch](README.md#patch) reaches each window, is [serve-files-to-studio.md](serve-files-to-studio.md). `Core::accept` and what it rejects is [accepting-a-patch.md](accepting-a-patch.md). A change to the project file itself is not read; it gives the note `the project file changed; restart tether to use it`.

### A message from a window

```text
heard(number, bytes):
    another_is_live = some other client is live
    client = clients[number], or return                    # a client already dropped
    was_live = client.is_live()
    setting = Setting { project: project.name, mode, authority: core.authority,
                        built: built (mutable), another_is_live }
    proposal = client.received(bytes, core.tree, core.journal, setting)
    on Err(problem):
        eprint "error: Studio: {problem}"
        client.notice("error", problem)
        clients.remove(number)                              # closes the socket after the notice
        return
    if proposal:
        fitted = files.fitted(core.tree, proposal.patch)
        if proposal.receipt is First and not agrees_to_everything
                and not commands::agrees_to(files.at_stake(tree, proposal.patch), ...):
            clients.remove(number).notice("error",
                "The first sync was declined in the terminal, so nothing was changed.")
            return
        accepted = core.accept(client.origin(), proposal.base, proposal.patch, proposal.fragment)
        client.settled(proposal.receipt, core.tree, accepted.rejected + fitted.rejected, core.journal.revision())
        for note in fitted.notes: client.notice("warn", note)
        files.reflect(core.tree, accepted.applied, now)     # queues file writes
        forward(accepted.applied)
    if client is now live and was_live is false: print "Studio connected."
```

`Client::received` (`server/client.rs`) decodes the frame and dispatches on the header's `type`. It returns a [proposal](README.md#proposal) when Studio's place should change the tree, `None` when the message needed only a reply, or an error that drops the window.

| Message from the plugin | Accepted in state | Handled by | Owned by |
| --- | --- | --- | --- |
| `hello` | any | `Client::received` | [serve-first-sync.md](serve-first-sync.md) |
| `tree` | `Walking`, `Uploading`; any other state is the error `the plugin sent a tree nobody asked for` | `Client::received`, `Client::uploaded` | [serve-first-sync.md](serve-first-sync.md) |
| `change` | `Live`, and the mode is not `files`; otherwise dropped without a reply | `server::client::changed` | [serve-studio-to-files.md](serve-studio-to-files.md) |
| `applied` | any | ignored | [serve-files-to-studio.md](serve-files-to-studio.md) |

A header that does not decode, or names no known type, is an error and drops the window. The [receipt](README.md#receipt) decides what `Client::settled` replies: `Receipt::First` is the first sync ([serve-first-sync.md](serve-first-sync.md#which-side-wins)), `Receipt::Live` a live change ([serve-studio-to-files.md](serve-studio-to-files.md)). `files.fitted` and `files.reflect` are owned by those two files as well. The notes `fitted` returns go only to the window that sent the proposal, not to the terminal.

### Forwarding

```text
forward(applied):
    if applied is empty: return
    entry = core.journal.latest()                           # the entry just recorded for applied
    for client in clients: client.entry(entry, core.tree)   # sends a patch to each live client but the entry's origin
    if applied added, removed or moved anything, or renamed anything: sourcemap.is_stale = true
```

The [origin](README.md#origin) check in `Client::entry` keeps a window from being sent its own edit back. What the patch holds is [serve-files-to-studio.md](serve-files-to-studio.md).

### Scheduling the next file write

File writes are delayed so that a burst of edits from Studio becomes one write of the final state. `Files::next_write` (`files/write.rs`) is the earlier of the last queued edit plus 1 s (`QUIET_FOR`) and the first queued edit plus 5 s (`LONGEST_WAIT`), or nothing when the queue is empty. The loop sleeps until that moment, so no timer thread is needed.

```text
write_what_is_due():
    due = files.next_write()
    if due is none or due > now: return
    written = files.write(core.tree, core.journal.revision())
    for note in written.notes: say("warn", note)
    if written.written or written.deleted is not empty: sourcemap.is_stale = true
```

What `Files::write` does is [serve-studio-to-files.md](serve-studio-to-files.md).

### Keeping the sourcemap

```text
keep_the_sourcemap():
    kept = sourcemap, or return                             # no --sourcemap
    if not kept.is_stale: return
    kept.is_stale = false
    text = sourcemap::written(core.tree, project.folder, id -> files.paths(id))
    if text == kept.text: return
    written(kept.path, text)                                # creates the parent folder
        ok    -> kept.text = text
        error -> eprint "warning: {problem}"                # kept.text stays old
```

`Kept::at` starts stale with empty text, so the file is written before the first event. It goes stale only when a path can have changed: something was added, removed, moved or renamed in the tree (`forward`), or a file was written or deleted (`write_what_is_due`). A property change alone does not regenerate it. A failed write is not retried until the next time it goes stale. The format is [sourcemap.md](sourcemap.md). `tether sourcemap --watch` reuses `Session` with no clients, `Mode::Files` and a kept sourcemap (`commands::serve::keep_a_sourcemap`); it is [sourcemap.md](sourcemap.md) as well.

### Saying something

`Session::say(level, text)` prints `{level}: {text}` on stderr and sends the same text as a notice to every live window. It carries the notes from `files.changed` and `files.write`.

## Modes

The [mode](README.md#mode) turns off one direction, on the side where that direction starts.

| | `two-way` | `files` | `studio` |
| --- | --- | --- | --- |
| File watcher (CLI, `serve`) | on | on | not started |
| `change` messages (CLI, `Client::received`) | accepted when live | dropped | accepted when live |
| Capture of Studio edits (plugin, `handlers.welcome` and `handlers.bind`) | armed | not armed | armed |
| First sync | decided by built place, other live windows and `--auth` | files win | Studio wins |

The plugin learns the mode from `welcome.mode`. In `files` mode the CLI also drops any `change` that arrives. The first-sync rule is in [serve-first-sync.md](serve-first-sync.md#which-side-wins).

## Several windows

Any number of Studio windows can connect; each socket is one `Client`, keyed by its connection number, and each has its own [origin](README.md#origin), `Origin::Client(number)`. What a window does affects the others in four places:

1. A first sync in `two-way` mode lets files win when another window is already live, so a second window never overwrites what the first one made ([serve-first-sync.md](serve-first-sync.md#which-side-wins)). In `studio` mode it does not: a second window's place wins and is forwarded to the first.
2. Every accepted patch, whatever its origin, is forwarded to every live window except the one it came from.
3. `say` sends file notes to every live window.
4. The launch key is claimed by the first window whose `hello` carries it (`Built.claimed`); any later window with the same key gets a full upload.

`Studio connected.` and `Studio disconnected.` are printed once per window.

## A window leaving

```text
studio(Event::Closed { client }):
    removed = clients.remove(client)
    if removed was live: print "Studio disconnected."
```

Nothing else is undone: the tree keeps what the window's changes made, queued writes stay queued, a claimed launch key stays claimed, and nothing is sent to other windows. A window that closes during its first sync prints nothing. A window the CLI dropped itself (an error, or a declined first sync) has already been removed, so its later `Closed` event finds nothing. On the plugin's side, the socket closing clears the [binding](README.md#binding) and stops [capture](README.md#capture) (`Session.forget`), and the plugin reconnects by itself the next time it finds a server with the same project key, unless the window was told of an error or the user pressed Disconnect ([serve-first-sync.md](serve-first-sync.md#walkthrough), step 2).

## How the command ends

- `serve` has no successful return. The loop ends only if the channel disconnects, which needs every sender dropped; the endpoint's accept thread holds one for as long as the process lives.
- The code installs no Ctrl+C handler, so the operating system's default ends the process. Writes still in the queue (not yet due) are not written, the sockets are not closed with a close frame, and the cached place is left where it is.
- Every error before the loop (loading or reading the project, the watcher, `--open`, no free port) returns `Err`, and `main` prints `error: {problem}` and exits with failure.
