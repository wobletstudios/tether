local serializationService = game:GetService("SerializationService")

local server = require("../Server")

return function(_arguments: { string }, note: (line: string) -> ()): ()
    local folder: Folder = Instance.new("Folder")
    folder.Name = "Holder"

    local kept: Folder = Instance.new("Folder")
    kept.Name = "Kept"
    kept.Parent = folder

    local hidden: Folder = Instance.new("Folder")
    hidden.Name = "Hidden"
    hidden.Archivable = false
    hidden.Parent = folder

    local below: Folder = Instance.new("Folder")
    below.Name = "BelowHidden"
    below.Parent = hidden

    local dumped: any = server.dump(serializationService:SerializeInstancesAsync({ folder }))
    local names: { string } = {}
    for _, child in dumped.roots[1].children do
        table.insert(names, child.name)
    end
    note(`a parent with a non-archivable child serializes its children as: {table.concat(names, ", ")}`)

    local serialized: boolean, result: any = pcall(function(): buffer
        return serializationService:SerializeInstancesAsync({ hidden })
    end)
    if serialized then
        local alone: any = server.dump(result)
        note(`a non-archivable root serializes {#alone.roots} roots`)
    else
        note(`a non-archivable root: {result}`)
    end

    folder:Destroy()
end
