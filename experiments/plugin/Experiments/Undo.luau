local changeHistoryService = game:GetService("ChangeHistoryService")
local runService = game:GetService("RunService")
local serializationService = game:GetService("SerializationService")

local measure = require("../Measure")
local server = require("../Server")

local FRAMES_TO_WAIT_FOR_AN_UNDO: number = 60

local function undoOnlyOurs(name: string, done: () -> boolean): string
    local canUndo: boolean, action: string? = changeHistoryService:GetCanUndo()
    if not canUndo then
        return "nothing can be undone"
    end
    if action ~= name then
        return `the next undo is "{action}", not ours, so it was left alone`
    end

    changeHistoryService:Undo()
    local frames: number = 0
    while not done() and frames < FRAMES_TO_WAIT_FOR_AN_UNDO do
        runService.Heartbeat:Wait()
        frames += 1
    end

    return if done() then `undone after {frames} frames` else `not undone after {frames} frames`
end

return function(_arguments: { string }, note: (line: string) -> ()): ()
    local root: Instance = serializationService:DeserializeInstancesAsync(server.get("/generate.rbxm?Part=10000"))[1]

    local recording: string? = changeHistoryService:TryBeginRecording("HarnessAdd", "HarnessAdd")
    if not recording then
        note("no recording could be started")
        root:Destroy()
        return
    end
    local parented = measure.run(function(): nil
        root.Parent = workspace
        return nil
    end)
    local finished = measure.run(function(): nil
        changeHistoryService:FinishRecording(recording, Enum.FinishRecordingOperation.Commit)
        return nil
    end)
    note(`10,000 parts added inside a recording: parent {measure.describe(parented)}; finish {measure.describe(finished)}`)

    local undone = measure.run(function(): string
        return undoOnlyOurs("HarnessAdd", function(): boolean
            return root.Parent == nil
        end)
    end)
    note(`undo of that addition: {undone.value}; {measure.describe(undone)}`)
    root:Destroy()

    local unrecorded: Part = Instance.new("Part")
    unrecorded.Name = "HarnessUnrecorded"
    unrecorded.Parent = workspace
    runService.Heartbeat:Wait()

    local recorded: Part = Instance.new("Part")
    recorded.Name = "HarnessRecorded"
    local second: string? = changeHistoryService:TryBeginRecording("HarnessSecond", "HarnessSecond")
    if second then
        recorded.Parent = workspace
        changeHistoryService:FinishRecording(second, Enum.FinishRecordingOperation.Commit)
        runService.Heartbeat:Wait()

        local first: string = undoOnlyOurs("HarnessSecond", function(): boolean
            return recorded.Parent == nil
        end)
        note(`a recorded addition after an unrecorded one: {first}; the unrecorded part is {if unrecorded.Parent then "still there" else "gone too"}`)

        local canUndo: boolean, action: string? = changeHistoryService:GetCanUndo()
        note(`the next undo after that: {if canUndo then `"{action}"` else "nothing"}`)
    end

    unrecorded:Destroy()
    recorded:Destroy()
end
