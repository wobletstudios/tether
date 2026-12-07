local logService = game:GetService("LogService")
local runService = game:GetService("RunService")

local HITCH_SECONDS: number = 0.05
local SECONDS_RECORDED: number = 600
local SECONDS_WATCHING_THE_TREE: number = 300
local MOST_TREE_CHANGES: number = 200

export type Hitch = {
    at: number,
    seconds: number,
}

export type Line = {
    at: number,
    text: string,
}

local frames = {
    loadedAt = DateTime.now().UnixTimestampMillis / 1000,
    count = 0,
    longest = 0,
    hitches = {} :: { Hitch },
    lines = {} :: { Line },
    treeChanges = {} :: { Line },
    atLoad = {} :: { [Instance]: string },
}

local function wall(): number
    return DateTime.now().UnixTimestampMillis / 1000
end

function frames.start(): ()
    local started: number = os.clock()
    local connection: RBXScriptConnection
    connection = runService.Heartbeat:Connect(function(seconds: number): ()
        if os.clock() - started > SECONDS_RECORDED then
            connection:Disconnect()
            return
        end
        frames.count += 1
        frames.longest = math.max(frames.longest, seconds)
        if seconds >= HITCH_SECONDS then
            table.insert(frames.hitches, { at = wall(), seconds = seconds })
        end
    end)
    local function treeChange(verb: string): (instance: Instance) -> ()
        return function(instance: Instance): ()
            if
                os.clock() - started < SECONDS_WATCHING_THE_TREE
                and #frames.treeChanges < MOST_TREE_CHANGES
                and instance:IsDescendantOf(workspace) and string.find(instance:GetFullName(), "Workplate", 1, true) ~= nil
            then
                local described: string = `{verb} {instance:GetFullName()} ({instance.ClassName})`
                table.insert(frames.treeChanges, { at = wall(), text = described })
            end
        end
    end
    local workplateAtLoad: Instance? = workspace:FindFirstChild("Workplate")
    if workplateAtLoad then
        for _, descendant in workplateAtLoad:GetDescendants() do
            frames.atLoad[descendant] = `{descendant:GetFullName()} ({descendant.ClassName})`
        end
    end
    task.spawn(function(): ()
        local last: number = -1
        while os.clock() - started < SECONDS_WATCHING_THE_TREE do
            local workplate: Instance? = workspace:FindFirstChild("Workplate")
            local count: number = if workplate then #workplate:GetDescendants() + 1 else 0
            if count ~= last then
                table.insert(frames.treeChanges, { at = wall(), text = `Workplate holds {count}` })
                last = count
            end
            task.wait(0.25)
        end
    end)
    game.DescendantAdded:Connect(treeChange("added"))
    game.DescendantRemoving:Connect(treeChange("removing"))
    logService.MessageOut:Connect(function(message: string): ()
        if string.find(message, "[tether]", 1, true) == 1 then
            table.insert(frames.lines, { at = wall(), text = message })
        end
    end)
end

return frames
