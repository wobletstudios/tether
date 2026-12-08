local serializationService = game:GetService("SerializationService")
local workspace = game:GetService("Workspace")

local server = require("../Server")

local function add(under: Instance, name: string, note: (line: string) -> (), started: number): ()
    local holder: Folder = Instance.new("Folder")
    holder.Name = name
    holder.Parent = under
    task.wait()
    local inside: StringValue = Instance.new("StringValue")
    inside.Name = `{name}Inside`
    inside.Value = "kept"
    inside.Parent = holder
    note(string.format("%.1f s: added %s", os.clock() - started, name))
end

-- `drop`: parents the stored model, then adds under its root at the seconds given.
-- `add`: adds under the root already in Workspace every half second for the seconds given.
return function(arguments: { string }, note: (line: string) -> ()): ()
    local started: number = os.clock()
    if arguments[1] == "add" then
        local root: Instance = workspace:FindFirstChild(arguments[2]) :: Instance
        local seconds: number = tonumber(arguments[3]) or 14
        local count: number = 0
        while os.clock() - started < seconds do
            count += 1
            add(root, `Joining{count}`, note, started)
            task.wait(0.5)
        end
        return
    end

    local roots: { Instance } = serializationService:DeserializeInstancesAsync(server.get("/stored?units"))
    for _, root in roots do
        root.Parent = workspace
    end
    local landed: number = os.clock()
    note(`parented {roots[1].Name}`)
    if arguments[1] == "gone" then
        task.wait(tonumber(arguments[2]) or 1)
        roots[1]:Destroy()
        note(string.format("%.1f s: destroyed it", os.clock() - landed))
        task.wait(3)
        add(workspace, "After", note, landed)
        task.wait(5)
        return
    end
    for index = 2, #arguments do
        local at: number = tonumber(arguments[index]) :: number
        task.wait(math.max(0, at - (os.clock() - landed)))
        add(roots[1], `Late{index - 1}`, note, landed)
    end
    task.wait(8)
end
