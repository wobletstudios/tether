local serializationService = game:GetService("SerializationService")
local workspace = game:GetService("Workspace")

local server = require("../Server")

return function(arguments: { string }, note: (line: string) -> ()): ()
    local name: string = arguments[1] or "units"
    local roots: { Instance } = serializationService:DeserializeInstancesAsync(server.get(`/stored?{name}`))
    local started: number = os.clock()
    for _, root in roots do
        root.Parent = workspace
    end
    note(string.format("parented %s into Workspace in %.0f ms", name, (os.clock() - started) * 1000))
end
