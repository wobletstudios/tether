local runService = game:GetService("RunService")
local serializationService = game:GetService("SerializationService")
local stats = game:GetService("Stats")
local workspace = game:GetService("Workspace")

local server = require("../Server")

local SECONDS_A_FRAME: number = 0.008
local FRAMES_TO_SETTLE: number = 120

local function settle(): ()
    for _ = 1, FRAMES_TO_SETTLE do
        runService.Heartbeat:Wait()
    end
end

return function(arguments: { string }, note: (line: string) -> ()): ()
    local root: Instance = serializationService:DeserializeInstancesAsync(server.get(`/stored?{arguments[1] or "units"}`))[1]

    local ids: { [Instance]: number } = {}
    ids[workspace] = 1
    local calls: number = 0
    local queued: number = 0
    local function heard(instance: Instance): ()
        calls += 1
        if ids[instance] == nil then
            local parent: Instance? = instance.Parent
            if parent ~= nil and ids[parent] ~= nil then
                queued += 1
            end
        end
    end

    local function parented(name: string, listening: boolean): ()
        calls = 0
        queued = 0
        local connection: RBXScriptConnection? = if listening then game.DescendantAdded:Connect(heard) else nil
        local started: number = os.clock()
        root.Parent = workspace
        local returned: number = os.clock() - started
        local callsOnReturn: number = calls
        runService.Heartbeat:Wait()
        local frame: number = os.clock() - started
        runService.Heartbeat:Wait()
        note(
            string.format(
                "%s: parenting returned in %.2f s and its frame ended at %.2f s; %d handler calls by the return, %d after two frames, %d queued",
                name,
                returned,
                frame,
                callsOnReturn,
                calls,
                queued
            )
        )
        if connection ~= nil then
            connection:Disconnect()
        end
        settle()
        root.Parent = nil
        settle()
    end

    parented("first time, nothing listening", false)
    parented("nothing listening", false)
    parented("one DescendantAdded on game", true)
    parented("nothing listening", false)
    parented("one DescendantAdded on game", true)

    local all: { Instance } = root:GetDescendants()
    table.insert(all, root)
    settle()
    local luauBefore: number = gcinfo()
    local totalBefore: number = stats:GetTotalMemoryUsageMb()
    local connections: { RBXScriptConnection } = table.create(#all)
    local childCalls: number = 0
    local function childHeard(): ()
        childCalls += 1
    end
    local work: number = 0
    local resumed: number = os.clock()
    local started: number = resumed
    for index, instance in all do
        connections[index] = instance.ChildAdded:Connect(childHeard)
        local now: number = os.clock()
        if now - resumed > SECONDS_A_FRAME then
            work += now - resumed
            task.wait()
            resumed = os.clock()
        end
    end
    work += os.clock() - resumed
    note(
        string.format(
            "connecting ChildAdded on %d instances: %.2f s of work, %.2f s on the clock at 8 ms a frame",
            #all,
            work,
            os.clock() - started
        )
    )
    settle()
    note(
        string.format(
            "memory with those connections: Luau %+.0f MB, Studio in all %+.0f MB",
            (gcinfo() - luauBefore) / 1024,
            stats:GetTotalMemoryUsageMb() - totalBefore
        )
    )

    local workspaceHeard: RBXScriptConnection = workspace.ChildAdded:Connect(childHeard)
    local before: number = os.clock()
    root.Parent = workspace
    local returned: number = os.clock() - before
    runService.Heartbeat:Wait()
    note(
        string.format(
            "a ChildAdded on every instance and on Workspace: parenting returned in %.2f s and its frame ended at %.2f s; %d handler calls",
            returned,
            os.clock() - before,
            childCalls
        )
    )
    workspaceHeard:Disconnect()
    settle()

    before = os.clock()
    for _, connection in connections do
        connection:Disconnect()
    end
    note(string.format("disconnecting them all, in one go: %.2f s", os.clock() - before))
end
