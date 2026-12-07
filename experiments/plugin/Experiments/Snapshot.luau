local serializationService = game:GetService("SerializationService")

local server = require("../Server")

return function(arguments: { string }, note: (line: string) -> ()): ()
    local everything: { Instance } = {}
    local counts: { string } = {}
    for _, name in arguments do
        local service: Instance = game:GetService(name)
        local count: number = 0
        for _, child in service:GetChildren() do
            if child.Archivable and child ~= workspace.CurrentCamera then
                table.insert(everything, child)
                count += 1
            end
        end
        table.insert(counts, `{name}={count}`)
    end
    server.post("/store?snapshot", serializationService:SerializeInstancesAsync(everything))
    note(table.concat(counts, " "))
end
