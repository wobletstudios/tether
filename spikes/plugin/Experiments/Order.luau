local serializationService = game:GetService("SerializationService")

local server = require("../Server")

local function names(instances: { Instance }): { string }
    local listed: { string } = {}
    for _, instance in instances do
        table.insert(listed, instance.Name)
    end

    return listed
end

local function dumpedNames(nodes: { any }): { string }
    local listed: { string } = {}
    for _, node in nodes do
        table.insert(listed, node.name)
    end

    return listed
end

local function same(left: { string }, right: { string }): string
    return if table.concat(left, ",") == table.concat(right, ",") then "yes" else "no"
end

return function(_arguments: { string }, note: (line: string) -> ()): ()
    local roots: { Instance } = serializationService:DeserializeInstancesAsync(server.get("/generate.rbxm?roots&Part=20&Script=5"))
    local written: { string } = {}
    for index = 1, 20 do
        table.insert(written, `Part{index}`)
    end
    for index = 1, 5 do
        table.insert(written, `Script{index}`)
    end
    note(`a file with several roots loads {#roots} roots; in file order: {same(names(roots), written)}`)
    for _, root in roots do
        root:Destroy()
    end

    local folder: Folder = Instance.new("Folder")
    local children: { Instance } = {}
    for index = 1, 50 do
        local child: Folder = Instance.new("Folder")
        child.Name = `Child{index}`
        child.Parent = folder
        table.insert(children, child)
    end
    children[10].Parent = nil
    children[10].Parent = folder

    local live: { string } = names(folder:GetChildren())
    local dumped: any = server.dump(serializationService:SerializeInstancesAsync({ folder }))
    note(`GetChildren puts a re-parented child last: {if live[50] == "Child10" then "yes" else "no"}`)
    note(`serialized child order matches GetChildren: {same(dumpedNames(dumped.roots[1].children), live)}`)

    local passed: { Instance } = { children[30], children[2], children[17] }
    local dumpedRoots: any = server.dump(serializationService:SerializeInstancesAsync(passed))
    note(`serialized root order matches the order passed: {same(dumpedNames(dumpedRoots.roots), names(passed))}`)

    folder:Destroy()
end
