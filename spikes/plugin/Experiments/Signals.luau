local runService = game:GetService("RunService")
local serverStorage = game:GetService("ServerStorage")

local WRITES: number = 100

type Timing = {
    sameStatement: number,
    mostHeartbeats: number,
}

local function timing(connect: (handler: () -> ()) -> RBXScriptConnection, write: (index: number) -> ()): Timing
    local heartbeats: number = 0
    local counting: RBXScriptConnection = runService.Heartbeat:Connect(function(): ()
        heartbeats += 1
    end)

    local firedAt: number? = nil
    local connection: RBXScriptConnection = connect(function(): ()
        firedAt = heartbeats
    end)

    local result: Timing = { sameStatement = 0, mostHeartbeats = 0 }
    for index = 1, WRITES do
        firedAt = nil
        local wroteAt: number = heartbeats
        write(index)

        if firedAt then
            result.sameStatement += 1
        end
        while not firedAt and heartbeats - wroteAt < 5 do
            runService.Heartbeat:Wait()
        end
        result.mostHeartbeats = math.max(result.mostHeartbeats, (firedAt or math.huge) - wroteAt)
    end

    connection:Disconnect()
    counting:Disconnect()
    return result
end

local function describe(result: Timing): string
    return `ran before the next statement {result.sameStatement} of {WRITES} times; at most {result.mostHeartbeats} Heartbeats after the write`
end

return function(_arguments: { string }, note: (line: string) -> ()): ()
    local read: boolean, behavior: any = pcall(function(): any
        return (workspace :: any).SignalBehavior
    end)
    note(`Workspace.SignalBehavior: {if read then behavior else `unreadable: {behavior}`}`)

    local part: Part = Instance.new("Part")
    part.Parent = serverStorage

    note(`Changed: {describe(timing(function(handler: () -> ()): RBXScriptConnection
        return part.Changed:Connect(handler)
    end, function(index: number): ()
        part.Transparency = index / (WRITES + 1)
    end))}`)

    note(`AttributeChanged: {describe(timing(function(handler: () -> ()): RBXScriptConnection
        return part.AttributeChanged:Connect(handler)
    end, function(index: number): ()
        part:SetAttribute("Count", index)
    end))}`)

    note(`ChildAdded: {describe(timing(function(handler: () -> ()): RBXScriptConnection
        return part.ChildAdded:Connect(handler)
    end, function(_index: number): ()
        Instance.new("Folder").Parent = part
    end))}`)

    part:Destroy()
end
