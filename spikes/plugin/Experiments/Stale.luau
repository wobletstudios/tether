local serializationService = game:GetService("SerializationService")

local server = require("../Server")

type Case = {
    words: string,
    name: string,
}

local CASES: { Case } = {
    { words = "stale&Part=3", name = "a property the engine never had" },
    { words = "retyped&Part=3", name = "Anchored written as a string" },
}

return function(_arguments: { string }, note: (line: string) -> ()): ()
    for _, case in CASES do
        local bytes: buffer = server.get(`/generate.rbxm?{case.words}`)
        local loaded: boolean, result: any = pcall(function(): { Instance }
            return serializationService:DeserializeInstancesAsync(bytes)
        end)
        if not loaded then
            note(`{case.name}: the file is rejected: {result}`)
            continue
        end

        local parts: { Instance } = result[1]:GetChildren()
        local first = parts[1] :: BasePart
        note(
            `{case.name}: loaded {#parts} parts; Anchored = {first.Anchored}, Size = {first.Size}, `
                .. `Index = {first:GetAttribute("Index")}`
        )
        result[1]:Destroy()
    end
end
