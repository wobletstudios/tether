local selection = game:GetService("Selection")
local serializationService = game:GetService("SerializationService")

local measure = require("../Measure")
local server = require("../Server")

return function(_arguments: { string }, note: (line: string) -> ()): ()
    local selected: { Instance } = selection:Get()
    if #selected == 0 then
        error("nothing is selected; select the instances to save and run it again", 0)
    end

    local serialized = measure.run(function(): buffer
        return serializationService:SerializeInstancesAsync(selected)
    end)
    note(`serialize the {#selected} selected: {measure.describe(serialized)}`)

    for line in string.gmatch(server.post("/report", serialized.value), "[^\n]+") do
        note(line)
    end
end
