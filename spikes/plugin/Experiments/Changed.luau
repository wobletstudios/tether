local changeHistoryService = game:GetService("ChangeHistoryService")
local runService = game:GetService("RunService")

local CAMERA_FRAMES: number = 120

type Seen = {
    instance: Instance,
    property: string,
}

return function(_arguments: { string }, note: (line: string) -> ()): ()
    local seen: { Seen } = {}
    local watched: { [Instance]: boolean } = {}
    local calls: number = 0
    local handlerSeconds: number = 0

    local connection: RBXScriptConnection = (game :: any).ItemChanged:Connect(function(instance: Instance, property: string): ()
        local started: number = os.clock()
        calls += 1
        if watched[instance] then
            table.insert(seen, { instance = instance, property = property })
        end
        handlerSeconds += os.clock() - started
    end)

    local part: Part = Instance.new("Part")
    part.Name = "ItemChangedProbe"
    part.Anchored = true
    part.Parent = workspace
    local folder: Folder = Instance.new("Folder")
    folder.Parent = part
    watched[part] = true
    watched[folder] = true

    local function fired(label: string, act: () -> ()): ()
        table.clear(seen)
        local acted: boolean, problem: any = pcall(act)
        local immediately: number = #seen
        runService.Heartbeat:Wait()
        runService.Heartbeat:Wait()

        local properties: { string } = {}
        for _, change in seen do
            table.insert(properties, change.property)
        end
        if not acted then
            note(`{label}: could not be done: {problem}`)
        elseif #seen == 0 then
            note(`{label}: ItemChanged did not fire`)
        else
            note(`{label}: fired for {table.concat(properties, ", ")}; {immediately} of {#seen} before the next statement`)
        end
    end

    fired("a property written by a plugin", function(): ()
        part.Transparency = 0.5
    end)
    fired("a rename", function(): ()
        part.Name = "ItemChangedProbe2"
    end)
    fired("an attribute set", function(): ()
        part:SetAttribute("Probe", 1)
    end)
    fired("a tag added", function(): ()
        part:AddTag("Probe")
    end)
    fired("a move", function(): ()
        part.CFrame = CFrame.new(0, 50, 0)
    end)
    fired("a folder's IconTint", function(): ()
        (folder :: any).IconTint = Color3.new(1, 0, 0)
    end)

    local settled: string? = changeHistoryService:TryBeginRecording("HarnessSettle", "HarnessSettle")
    if settled then
        changeHistoryService:FinishRecording(settled, Enum.FinishRecordingOperation.Commit)
    end
    runService.Heartbeat:Wait()

    local recording: string? = changeHistoryService:TryBeginRecording("HarnessProbe", "HarnessProbe")
    if recording then
        part.Transparency = 0.9
        changeHistoryService:FinishRecording(recording, Enum.FinishRecordingOperation.Commit)
        runService.Heartbeat:Wait()
        runService.Heartbeat:Wait()

        local canUndo: boolean, action: string? = changeHistoryService:GetCanUndo()
        if canUndo and action == "HarnessProbe" then
            fired("an undo of a recorded write", function(): ()
                changeHistoryService:Undo()
            end)
            note(`  after that undo, Transparency is {part.Transparency} and the part is {if part.Parent then "still parented" else "unparented"}`)
        else
            note(`an undo: the next undo is "{action}", not ours, so it was left alone`)
        end
    else
        note("an undo: no recording could be started")
    end

    local viaChanged: { string } = {}
    local changedConnection: RBXScriptConnection = part.Changed:Connect(function(property: string): ()
        table.insert(viaChanged, property)
    end)
    part:SetAttribute("Probe", 2)
    part:AddTag("Probe2")
    runService.Heartbeat:Wait()
    runService.Heartbeat:Wait()
    changedConnection:Disconnect()
    note(`Instance.Changed after an attribute and a tag: {if #viaChanged == 0 then "did not fire" else table.concat(viaChanged, ", ")}`)

    local camera: Camera = workspace.CurrentCamera
    local original: CFrame = camera.CFrame
    calls = 0
    handlerSeconds = 0
    for frame = 1, CAMERA_FRAMES do
        camera.CFrame = original * CFrame.Angles(0, math.rad(frame), 0)
        runService.Heartbeat:Wait()
    end
    camera.CFrame = original
    note(
        `while the camera turned for {CAMERA_FRAMES} frames: {calls} calls, `
            .. string.format("%.1f microseconds in the handler per frame", handlerSeconds / CAMERA_FRAMES * 1e6)
    )

    connection:Disconnect()
    part:Destroy()
end
