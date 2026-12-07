local serializationService = game:GetService("SerializationService")

local server = require("../Server")

local SERVICES: { string } = { "Workspace", "ReplicatedStorage" }

return function(_arguments: { string }, note: (line: string) -> ()): ()
    for _, name in SERVICES do
        local generated: Instance? = game:GetService(name):FindFirstChild("Generated")
        if not generated then
            note(`{name}: this place has no Generated folder there`)
            continue
        end

        local upload: buffer = serializationService:SerializeInstancesAsync({ generated })
        for _, line in string.split(server.post(`/compare?{name}`, upload), "\n") do
            note(line)
        end
    end
end
