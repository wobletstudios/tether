--!strict
local httpService = game:GetService("HttpService")
local serverStorage = game:GetService("ServerStorage")

local apply = require("./Apply")
local binding = require("./Binding")
local bridge = require("./Wire/Bridge")
local capture = require("./Capture")
local frame = require("./Wire/Frame")
local history = require("./History")
local ignored = require("./Ignored")
local joinTimer = require("./JoinTimer")
local upload = require("./Upload")
local widget = require("./Widget")

local PROTOCOL: number = 8
local LAUNCH_KEY_ATTRIBUTE: string = "TetherLaunch"
local LAUNCH_PORT_ATTRIBUTE: string = "TetherLaunchPort"
local SECONDS_BETWEEN_SWEEPS: number = 3
local SECONDS_BETWEEN_COUNTS: number = 0.5
local MOST_NOTICES: number = 20
local FILES_ONLY: string = "files"
local SECONDS_SHOWING_JOINED: number = 5

local session = {}

local view: widget.View = {
    status = "searching",
    project = nil,
    mode = nil,
    bound = 0,
    writing = false,
    joining = nil,
    servers = {},
    notices = {},
}
local mounted: widget.Mounted? = nil
local connection: bridge.Connection? = nil
local generation: number = 0
local revision: number = 0
local walks: upload.Walks = {}
local refs: { [string]: { string } } = {}
local anchors: { Instance } = {}
local reconnectTo: string? = nil
local portToAskFirst: number? = nil
local launchKey: string = ""
local launchKeyIsSpent: boolean = false
local sessionName: string? = nil
local hasJoined: boolean = false
local showingDrain: boolean = false
local summarized: capture.Drain? = nil

local function render(): ()
    if mounted ~= nil then
        mounted.show(view)
    end
end

local function note(level: "info" | "warn" | "error", text: string): ()
    table.insert(view.notices, { level = level, text = text })
    while #view.notices > MOST_NOTICES do
        table.remove(view.notices, 1)
    end
    render()
end

local function send(header: { [string]: any }, payload: buffer?): ()
    local current: bridge.Connection? = connection
    if current ~= nil then
        current.send(frame.encode(httpService:JSONEncode(header), payload))
    end
end

local function joinStep(step: string, text: string): ()
    joinTimer.step(step)
    view.joining = text
    render()
end

local function joined(): ()
    local finished: joinTimer.Finished? = joinTimer.finish()
    if finished == nil then
        return
    end
    local summary: string = string.format("Synced %d instances in %.1f s", view.bound, finished.seconds)
    print(`[Tether] {summary}: {finished.steps}`)
    view.joining = summary
    render()
    task.delay(SECONDS_SHOWING_JOINED, function(): ()
        if view.joining == summary then
            view.joining = nil
            render()
        end
    end)
end

local function sendingWords(drain: capture.Drain): string
    if drain.step == "walking" then
        return "Reading changes"
    elseif drain.step == "serializing" then
        return `Serializing: {drain.total - drain.sent} instances remaining`
    end

    return "Resolving"
end

local function forget(): ()
    history.endJoin()
    joinTimer.cancel()
    view.joining = nil
    capture.stop()
    binding.clear()
    walks = {}
    anchors = {}
    sessionName = nil
    hasJoined = false
    connection = nil
    showingDrain = false
    view.status = "offline"
    view.mode = nil
    view.bound = 0
    view.writing = false
    render()
end

-- Keeps the bindings and what capture collects, so that reconnecting to the same serve resumes
-- the session instead of syncing the whole place again.
local function hold(): ()
    history.endJoin()
    joinTimer.cancel()
    view.joining = nil
    capture.pause()
    connection = nil
    showingDrain = false
    view.status = "offline"
    view.writing = false
    render()
end

local function leave(): ()
    local current: bridge.Connection? = connection
    generation += 1
    forget()
    if current ~= nil then
        current.close()
    end
end

local handlers: { [string]: (header: any, payload: buffer?) -> () } = {}

function handlers.welcome(header: any): ()
    if header.resumed ~= nil then
        joinStep("resuming", "Sending what changed in Studio while Tether was away")
        view.status = "syncing"
        render()
        capture.resume(header.resumed.resend, function(): ()
            joinStep("catching up", "Applying what changed in the files while Tether was away")
            send({ type = "ready" })
        end)
        return
    end
    if hasJoined then
        capture.stop()
        binding.clear()
        anchors = {}
        hasJoined = false
    end
    sessionName = header.session
    refs = header.refs
    ignored.learn(header.ignored)
    view.project = header.project
    view.mode = header.mode
    view.status = "syncing"
    if header.mode ~= FILES_ONLY then
        capture.arm({
            refs = header.refs,
            send = send,
            revision = function(): number
                return revision
            end,
            failed = function(problem: string): ()
                reconnectTo = nil
                note("error", `Tether stopped sending Studio's changes: {problem}`)
                leave()
            end,
        })
    end
    render()
end

function handlers.pull(header: any): ()
    joinStep("reading", "Reading the place")
    local pulled = upload.pull(header)
    walks = pulled.walks
    anchors = pulled.anchors
    joinStep("comparing", "Tether is comparing the place with the files")
    send(pulled.header)
end

function handlers.fetch(header: any): ()
    joinStep("sending", "Sending what differs from the files")
    local fetched: { [string]: any } = upload.fetch(header, walks, refs, function(bytes: buffer): ()
        send({ type = "part", seq = 0 }, bytes)
    end)
    joinStep("comparing", "Tether is comparing what differs with the files")
    send(fetched)
end

function handlers.bind(header: any): ()
    joinStep("binding", "Matching the place's instances to the files")
    history.beginJoin()
    upload.bind(header, walks)
    walks = {}
    revision = header.revision
    view.bound = binding.count()
    render()
end

-- Capture waits for the join's last patch: a change sent before it would be taken as newer than
-- the files the patch then writes over it, leaving Studio and the files apart.
function handlers.joined(): ()
    hasJoined = true
    history.endJoin()
    if view.mode ~= FILES_ONLY then
        capture.go(anchors)
    end
    view.status = "live"
    joined()
end

function handlers.patch(header: any, payload: buffer?): ()
    if joinTimer.isRunning() then
        joinStep("applying", "Applying the files' changes")
    elseif view.status == "live" then
        view.status = "syncing"
        render()
    end
    local outcome: apply.Outcome = history.recorded(function(): apply.Outcome
        return apply.patch(header, payload)
    end)
    history.overwrote(outcome.sources)
    revision = header.revision
    send({ type = "applied", revision = header.revision })
    for _, failed in outcome.failed do
        note("warn", `Studio would not take {failed}`)
    end
    view.bound = binding.count()
    if not joinTimer.isRunning() and view.status == "syncing" and not capture.isDraining() then
        view.status = "live"
    end
    render()
end

function handlers.settled(header: any): ()
    capture.settled(header)
end

function handlers.writing(header: any): ()
    view.writing = header.waiting == true
    render()
end

function handlers.notice(header: any): ()
    if header.level == "error" then
        reconnectTo = nil
    end
    note(header.level, header.text)
end

local function connect(server: bridge.Server): ()
    if connection ~= nil then
        return
    end
    local resuming: boolean = hasJoined and sessionName ~= nil and server.key == reconnectTo
    generation += 1
    if not resuming then
        forget()
    end
    local mine: number = generation
    local inbox: { string } = {}
    local working: boolean = false
    reconnectTo = server.key
    portToAskFirst = server.port
    view.status = "connecting"
    view.project = server.project
    joinStep("connecting", `Connecting to {server.project}`)

    local function handle(message: string): ()
        local stoppedAt: string = "a message it could not read"
        local handled: boolean, problem: any = pcall(function(): ()
            local decoded = frame.decode(message)
            local header: any = httpService:JSONDecode(decoded.header)
            stoppedAt = `"{header.type}"`
            local handler = handlers[header.type]
            if handler ~= nil then
                handler(header, decoded.payload)
            end
        end)
        if not handled and mine == generation then
            reconnectTo = nil
            note("error", `Tether stopped at {stoppedAt}: {problem}`)
            leave()
        end
    end

    connection = bridge.connect(server.port, {
        opened = function(): ()
            if mine == generation then
                send({
                    type = "hello",
                    protocol = PROTOCOL,
                    launch = launchKey,
                    place = game.Name,
                    resume = if resuming
                        then { session = sessionName, revision = revision, awaiting = capture.awaiting() }
                        else nil,
                })
            end
        end,
        message = function(message: string): ()
            if mine ~= generation then
                return
            end
            table.insert(inbox, message)
            if working then
                return
            end
            working = true
            while #inbox > 0 and mine == generation do
                handle(table.remove(inbox, 1) :: string)
            end
            working = false
        end,
        closed = function(why: string?): ()
            if mine ~= generation then
                return
            end
            generation += 1
            if hasJoined then
                hold()
            else
                forget()
            end
            if why ~= nil then
                note("warn", `Lost the Tether server: {why}`)
            end
        end,
    })
end

local function look(): ()
    for _, port in bridge.ports(portToAskFirst) do
        local server: bridge.Server? = bridge.ask(port)
        if connection ~= nil then
            return
        end
        local listed: { widget.Server } = {}
        for _, other in view.servers do
            if other.port ~= port then
                table.insert(listed, other)
            end
        end
        if server ~= nil then
            table.insert(listed, { port = port, project = server.project })
            table.sort(listed, function(one: widget.Server, other: widget.Server): boolean
                return one.port < other.port
            end)
        end
        view.servers = listed
        view.status = if #listed == 0 then "searching" else "offline"
        render()

        if server ~= nil then
            local wasLaunchedForThis: boolean = launchKey ~= "" and not launchKeyIsSpent and server.launch == launchKey
            if wasLaunchedForThis or (reconnectTo ~= nil and server.key == reconnectTo) then
                launchKeyIsSpent = true
                connect(server)
                return
            end
        end
    end
end

function session.start(plugin: Plugin): ()
    local stored: any = serverStorage:GetAttribute(LAUNCH_KEY_ATTRIBUTE)
    launchKey = if type(stored) == "string" then stored else ""
    serverStorage:SetAttribute(LAUNCH_KEY_ATTRIBUTE, nil)
    local stamped: any = serverStorage:GetAttribute(LAUNCH_PORT_ATTRIBUTE)
    portToAskFirst = if type(stamped) == "number" then stamped else nil
    serverStorage:SetAttribute(LAUNCH_PORT_ATTRIBUTE, nil)

    mounted = widget.mount(plugin, {
        connect = function(port: number): ()
            local server: bridge.Server? = bridge.ask(port)
            if server == nil then
                note("warn", `No Tether server answers on port {port} any more`)
                return
            end
            connect(server)
        end,
        disconnect = function(): ()
            reconnectTo = nil
            leave()
        end,
    })
    render()

    local joinUndone: RBXScriptConnection = history.whenJoinIsUndone(function(): ()
        if connection == nil then
            return
        end
        reconnectTo = nil
        leave()
        note("info", "You undid the sync with Tether, so Tether disconnected. Connect again to sync.")
    end)

    local running: boolean = true
    plugin.Unloading:Connect(function(): ()
        joinUndone:Disconnect()
        running = false
        reconnectTo = nil
        leave()
        if mounted ~= nil then
            mounted.destroy()
            mounted = nil
        end
    end)

    task.spawn(function(): ()
        while running do
            if connection == nil then
                look()
            end
            task.wait(SECONDS_BETWEEN_SWEEPS)
        end
    end)
    task.spawn(function(): ()
        while running do
            task.wait(SECONDS_BETWEEN_COUNTS)
            local drain: capture.Drain? = capture.drain()
            local draining: boolean = capture.isDraining()
            local shown: string = view.status
            local said: string? = view.joining
            if view.status == "live" and draining then
                view.status = "syncing"
                showingDrain = true
            elseif showingDrain and not draining then
                showingDrain = false
                if view.status == "syncing" and not joinTimer.isRunning() then
                    view.status = "live"
                end
            end
            if drain ~= nil and showingDrain then
                view.joining = sendingWords(drain)
            elseif drain ~= nil and drain.finished ~= nil and summarized ~= drain then
                summarized = drain
                local summary: string =
                    string.format("Synced %d new instances in %.1f s", drain.total, drain.finished - drain.since)
                view.joining = summary
                print(
                    string.format(
                        "[Tether] %s: walking %.1f s, packing %.1f s, serializing %.1f s, waiting on tether %.1f s",
                        summary,
                        drain.walking,
                        drain.packing,
                        drain.serializing,
                        drain.waiting
                    )
                )
                task.delay(SECONDS_SHOWING_JOINED, function(): ()
                    if view.joining == summary then
                        view.joining = nil
                        render()
                    end
                end)
            end
            local bound: number = binding.count()
            local counting: boolean = (view.status == "live" or showingDrain) and bound ~= view.bound
            if counting then
                view.bound = bound
            end
            if counting or view.status ~= shown or view.joining ~= said then
                render()
            end
        end
    end)
end

return session
