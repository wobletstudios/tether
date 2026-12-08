local LAUNCH_KEY_ATTRIBUTE: string = "TetherLaunch"
local MARKER_ATTRIBUTE: string = "HarnessMarker"
local launchKeyOnFirstLine: string = game:GetService("ServerStorage"):GetAttribute(LAUNCH_KEY_ATTRIBUTE) or ""

local httpService = game:GetService("HttpService")
local runService = game:GetService("RunService")
local serverStorage = game:GetService("ServerStorage")

local frames = require("@self/Frames")
local server = require("@self/Server")

frames.start()

type Experiment = (arguments: { string }, note: (line: string) -> ()) -> ()

local EXPERIMENTS: { [string]: Experiment } = {
    archivable = require("@self/Experiments/Archivable"),
    built = require("@self/Experiments/Built"),
    calls = require("@self/Experiments/Calls"),
    changed = require("@self/Experiments/Changed"),
    copies = require("@self/Experiments/Copies"),
    cost = require("@self/Experiments/Cost"),
    drag = require("@self/Experiments/Drag"),
    drive = require("@self/Experiments/Drive"),
    drop = require("@self/Experiments/Drop"),
    edit = require("@self/Experiments/Edit"),
    frames = require("@self/Experiments/Frames"),
    editing = require("@self/Experiments/Editing"),
    http = require("@self/Experiments/Http"),
    joints = require("@self/Experiments/Joints"),
    pwalk = require("@self/Experiments/Pwalk"),
    watch = require("@self/Experiments/Watch"),
    connects = require("@self/Experiments/Connects"),
    late = require("@self/Experiments/Late"),
    look = require("@self/Experiments/Look"),
    live = require("@self/Experiments/Live"),
    load = require("@self/Experiments/Load"),
    migrate = require("@self/Experiments/Migrate"),
    order = require("@self/Experiments/Order"),
    parallel = require("@self/Experiments/Parallel"),
    refs = require("@self/Experiments/Refs"),
    save = require("@self/Experiments/Save"),
    services = require("@self/Experiments/Services"),
    signals = require("@self/Experiments/Signals"),
    snapshot = require("@self/Experiments/Snapshot"),
    socket = require("@self/Experiments/Socket"),
    splice = require("@self/Experiments/Splice"),
    spliced = require("@self/Experiments/Spliced"),
    stale = require("@self/Experiments/Stale"),
    subtree = require("@self/Experiments/Subtree"),
    terrain = require("@self/Experiments/Terrain"),
    undo = require("@self/Experiments/Undo"),
    update = require("@self/Experiments/Update"),
    voxels = require("@self/Experiments/Voxels"),
    writable = require("@self/Experiments/Writable"),
}

local SECONDS_BETWEEN_LOOKS: number = 1
local REFUSED_BY_THE_REQUEST_LIMIT: string = "Number of requests exceeded limit"

local function names(): string
    local sorted: { string } = {}
    for name in EXPERIMENTS do
        table.insert(sorted, name)
    end
    table.sort(sorted)

    return table.concat(sorted, ", ")
end

local function run(offer: server.Offer): server.Outcome
    local lines: { string } = {}

    local function note(line: string): ()
        table.insert(lines, line)
        print(`[harness] {line}`)
    end

    local experiment: Experiment? = EXPERIMENTS[offer.experiment]
    if not experiment then
        note(`no experiment is named {offer.experiment}; there are: {names()}`)
        return { ok = false, lines = lines }
    end

    local ok: boolean, problem: any = pcall(experiment, offer.arguments, note)
    if not ok then
        note(`stopped: {problem}`)
    end

    return { ok = ok, lines = lines }
end

if not runService:IsEdit() then
    return
end

local looking: boolean = true
local client: string = httpService:GenerateGUID(false)

plugin.Unloading:Connect(function(): ()
    looking = false
end)

local function deliver(outcome: server.Outcome): ()
    local started: number = os.clock()
    local refusals: number = 0
    local sending: server.Outcome = outcome

    while looking do
        local delivered: boolean, problem: any = pcall(server.result, sending)
        if delivered or not string.find(tostring(problem), REFUSED_BY_THE_REQUEST_LIMIT, 1, true) then
            return
        end

        task.wait(SECONDS_BETWEEN_LOOKS)
        refusals += 1
        local lines: { string } = table.clone(outcome.lines)
        table.insert(
            lines,
            string.format("the request limit refused this result %d times over %.0f s", refusals, os.clock() - started)
        )
        sending = { ok = outcome.ok, lines = lines }
    end
end

while looking do
    local offer: server.Offer? = server.next({
        client = client,
        marker = tostring(serverStorage:GetAttribute(MARKER_ATTRIBUTE) or ""),
        launchKeyOnFirstLine = launchKeyOnFirstLine,
        launchKey = serverStorage:GetAttribute(LAUNCH_KEY_ATTRIBUTE) or "",
    })
    if offer then
        deliver(run(offer))
    end

    task.wait(SECONDS_BETWEEN_LOOKS)
end
