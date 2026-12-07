local httpService = game:GetService("HttpService")
local serializationService = game:GetService("SerializationService")

local measure = require("../Measure")
local server = require("../Server")

local COUNTS: { number } = { 1, 1000 }

return function(_arguments: { string }, note: (line: string) -> ()): ()
    for _, count in COUNTS do
        local route: string = `/generate.rbxm?roots&compression=none&Part={count}`
        local live: { Instance } = serializationService:DeserializeInstancesAsync(server.get(route))

        local values: { any } = {}
        for index = 1, count do
            values[index] = { t = "Vector3", v = { index, 2, 3 } }
        end
        local header: string = httpService:JSONEncode(values)

        local tagged = measure.run(function(): nil
            local decoded: { any } = httpService:JSONDecode(header)
            for index, instance in live do
                local value: { number } = decoded[index].v;
                (instance :: BasePart).Size = Vector3.new(value[1], value[2], value[3])
            end
            return nil
        end)

        local payload: buffer = server.get(route)
        local carried = measure.run(function(): nil
            local carriers: { Instance } = serializationService:DeserializeInstancesAsync(payload)
            for index, instance in live do
                (instance :: BasePart).Size = (carriers[index] :: BasePart).Size
            end
            for _, carrier in carriers do
                carrier:Destroy()
            end
            return nil
        end)

        note(`one property on {count}: as tagged values {measure.describe(tagged)}, {#header} bytes`)
        note(`one property on {count}: from carriers {measure.describe(carried)}, {buffer.len(payload)} bytes`)

        for _, instance in live do
            instance:Destroy()
        end
    end
end
