local serializationService = game:GetService("SerializationService")

local measure = require("../Measure")
local server = require("../Server")

return function(arguments: { string }, note: (line: string) -> ()): ()
    local bytes: buffer = server.get(`/generate.rbxm?{table.concat(arguments, "&")}`)

    local deserialized = measure.run(function(): { Instance }
        return serializationService:DeserializeInstancesAsync(bytes)
    end)
    local root: Instance = deserialized.value[1]
    local count: number = #root:GetChildren()

    local parented = measure.run(function(): nil
        root.Parent = workspace
        return nil
    end)
    local serialized = measure.run(function(): buffer
        return serializationService:SerializeInstancesAsync({ root })
    end)
    local unparented = measure.run(function(): nil
        root.Parent = nil
        return nil
    end)

    note(`{table.concat(arguments, " ")}: {count} instances, {buffer.len(bytes)} bytes in, {buffer.len(serialized.value)} bytes out`)
    note(`  deserialize {measure.describe(deserialized)}`)
    note(`  parent      {measure.describe(parented)}`)
    note(`  serialize   {measure.describe(serialized)}`)
    note(`  unparent    {measure.describe(unparented)}`)

    root:Destroy()
end
