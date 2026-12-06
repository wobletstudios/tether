local changeHistoryService = game:GetService("ChangeHistoryService")
local runService = game:GetService("RunService")
local serializationService = game:GetService("SerializationService")
local serverStorage = game:GetService("ServerStorage")

local measure = require("../Measure")
local server = require("../Server")

type Timings = {
    seconds: { number },
    longestFrames: { number },
}

type Recording = {
    kept: boolean,
    begin: { number },
    finish: { number },
}

local ROUNDS: number = 5
local SECONDS_OF_PARENTING_A_FRAME: number = 0.004
local LAUNCH_KEY_ATTRIBUTE: string = "TetherLaunch"
local STORED_AS: string = "edit"
local FRAMES_TO_SETTLE: number = 3
local WITHOUT_RECORDING: string = "norecord"
local WITH_HISTORY_CLEARED: string = "reset"

local function timings(): Timings
    return { seconds = {}, longestFrames = {} }
end

local function keep<T>(into: Timings, measured: measure.Measured<T>): T
    table.insert(into.seconds, measured.seconds)
    table.insert(into.longestFrames, measured.longestFrame)
    return measured.value
end

local function spread(values: { number }): string
    local sorted: { number } = table.clone(values)
    table.sort(sorted)
    return string.format("median %.1f ms, worst %.1f ms", sorted[math.ceil(#sorted / 2)] * 1000, sorted[#sorted] * 1000)
end

local function describe(of: Timings): string
    return `{spread(of.seconds)}; longest frame {spread(of.longestFrames)}`
end

local function clocked(into: { number }, work: () -> ()): ()
    local started: number = os.clock()
    work()
    table.insert(into, os.clock() - started)
end

local function each(values: { number }): string
    local shown: { string } = {}
    for _, seconds in values do
        table.insert(shown, string.format("%.0f", seconds * 1000))
    end
    return `{table.concat(shown, ", ")} ms`
end

local function recorded(recording: Recording, work: () -> ()): ()
    if not recording.kept then
        work()
        return
    end

    local id: string?
    clocked(recording.begin, function(): ()
        id = changeHistoryService:TryBeginRecording("HarnessEdit", "HarnessEdit")
    end)
    work()
    clocked(recording.finish, function(): ()
        if id then
            changeHistoryService:FinishRecording(id, Enum.FinishRecordingOperation.Commit)
        end
    end)
end

local function describeRecording(recording: Recording): string
    if not recording.kept then
        return "no undo recording was made"
    end
    return `begin the undo recording, each round: {each(recording.begin)}; finish it: {each(recording.finish)}`
end

local function settle(): ()
    for _ = 1, FRAMES_TO_SETTLE do
        runService.Heartbeat:Wait()
    end
end

local function swapChildrenInParts(live: Instance, loaded: Instance): Instance
    local incoming: { Instance } = loaded:GetChildren()
    local outgoing: { Instance } = live:GetChildren()
    local removed: Folder = Instance.new("Folder")

    local index: number = 1
    local last: number = math.max(#incoming, #outgoing)
    while index <= last do
        local frameStarted: number = os.clock()
        while index <= last and os.clock() - frameStarted < SECONDS_OF_PARENTING_A_FRAME do
            if outgoing[index] then
                outgoing[index].Parent = removed
            end
            if incoming[index] then
                incoming[index].Parent = live
            end
            index += 1
        end
        runService.Heartbeat:Wait()
    end

    return removed
end

return function(arguments: { string }, note: (line: string) -> ()): ()
    if serverStorage:GetAttribute(LAUNCH_KEY_ATTRIBUTE) == nil then
        error("this only runs in a place the harness built, so no real place gets a large model in its undo history", 0)
    end

    local words: { string } = {}
    local keepRecording: boolean = true
    for _, argument in arguments do
        if argument == WITHOUT_RECORDING then
            keepRecording = false
        elseif argument == WITH_HISTORY_CLEARED then
            changeHistoryService:ResetWaypoints()
        else
            table.insert(words, argument)
        end
    end

    local generated: buffer = server.get(`/generate.rbxm?{table.concat(words, "&")}`)
    local live: Instance = serializationService:DeserializeInstancesAsync(generated)[1]
    live.Parent = workspace
    local edited: Instance = live:FindFirstChildWhichIsA("BasePart", true) or live:GetChildren()[1]
    settle()

    local serialize: Timings = timings()
    local store: Timings = timings()
    local saved: buffer = generated
    local said: string = ""
    for round = 1, ROUNDS do
        edited.Name = `Edited{round}`
        saved = keep(serialize, measure.run(function(): buffer
            return serializationService:SerializeInstancesAsync({ live })
        end))
        said = keep(store, measure.run(function(): string
            return server.post(`/store?{STORED_AS}`, saved)
        end))
    end
    note(`{table.concat(arguments, " ")}: {#live:GetDescendants()} instances under {#live:GetChildren()} children, {buffer.len(saved)} bytes when saved`)
    note(`an edit in Studio, to the file ({ROUNDS} rounds):`)
    note(`  serialize the model: {describe(serialize)}`)
    note(`  send, hash and write: {describe(store)}`)
    note(`    {said}`)

    local fetch: Timings = timings()
    local deserialize: Timings = timings()
    local atOnce: Timings = timings()
    local parenting: { number } = {}
    local unparenting: { number } = {}
    local recordingAtOnce: Recording = { kept = keepRecording, begin = {}, finish = {} }
    for _ = 1, ROUNDS do
        local bytes: buffer = keep(fetch, measure.run(function(): buffer
            return server.get(`/stored?{STORED_AS}`)
        end))
        local loaded: Instance = keep(deserialize, measure.run(function(): Instance
            return serializationService:DeserializeInstancesAsync(bytes)[1]
        end))
        local replaced: Instance = live
        keep(atOnce, measure.run(function(): nil
            recorded(recordingAtOnce, function(): ()
                clocked(parenting, function(): ()
                    loaded.Parent = replaced.Parent
                end)
                clocked(unparenting, function(): ()
                    replaced.Parent = nil
                end)
            end)
            return nil
        end))
        live = loaded
        replaced:Destroy()
        settle()
    end
    note(`a change to the file, to Studio ({ROUNDS} rounds):`)
    note(`  fetch the bytes: {describe(fetch)}`)
    note(`  deserialize: {describe(deserialize)}`)
    note(`  swap the whole model in one step: {describe(atOnce)}`)
    note(`    of that, parent the new one: {spread(parenting)}`)
    note(`    unparent the old one: {spread(unparenting)}`)
    note(`    {describeRecording(recordingAtOnce)}`)

    local inParts: Timings = timings()
    local recordingInParts: Recording = { kept = keepRecording, begin = {}, finish = {} }
    for _ = 1, ROUNDS do
        local loaded: Instance = serializationService:DeserializeInstancesAsync(saved)[1]
        settle()
        local removed: Instance = keep(inParts, measure.run(function(): Instance
            local removed: Instance
            recorded(recordingInParts, function(): ()
                removed = swapChildrenInParts(live, loaded)
            end)
            return removed
        end))
        removed:Destroy()
        loaded:Destroy()
        settle()
    end
    note(`  swap its children {SECONDS_OF_PARENTING_A_FRAME * 1000} ms a frame: {describe(inParts)}`)
    note(`    {describeRecording(recordingInParts)}`)

    local inPlace = measure.run(function(): nil
        (live:FindFirstChildWhichIsA("BasePart", true) or live:GetChildren()[1]).Name = "InPlace"
        return nil
    end)
    note(`one property set in place, for comparison: {measure.describe(inPlace)}`)

    live:Destroy()
end
