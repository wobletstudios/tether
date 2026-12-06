local serializationService = game:GetService("SerializationService")

local server = require("../Server")

type Probe = {
    words: string,
    read: (instance: any) -> string,
}

local PROBES: { Probe } = {
    {
        words = "MeshPart=2&old",
        read = function(instance: any): string
            return `MeshId "{instance.MeshId}", TextureID "{instance.TextureID}"`
        end,
    },
    {
        words = "Decal=2&old",
        read = function(instance: any): string
            return `Texture "{instance.Texture}"`
        end,
    },
    {
        words = "Sound=2&old",
        read = function(instance: any): string
            return `SoundId "{instance.SoundId}"`
        end,
    },
    {
        words = "ImageLabel=2&old",
        read = function(instance: any): string
            return `Image "{instance.Image}"`
        end,
    },
    {
        words = "TextLabel=2&old",
        read = function(instance: any): string
            return `Font {instance.Font.Name}, FontFace {instance.FontFace.Family} {instance.FontFace.Weight.Name}`
        end,
    },
    {
        words = "Part=2&old",
        read = function(instance: any): string
            return `BrickColor "{instance.BrickColor.Name}", Color {instance.Color}`
        end,
    },
}

local function destroy(instances: { Instance }): ()
    for _, instance in instances do
        instance:Destroy()
    end
end

return function(_arguments: { string }, note: (line: string) -> ()): ()
    for _, probe in PROBES do
        local old: buffer = server.get(`/generate.rbxm?{probe.words}`)
        local accepted: boolean, result: any = pcall(function(): { Instance }
            return serializationService:DeserializeInstancesAsync(old)
        end)
        if not accepted then
            note(`{probe.words}: the engine refused the old file: {result}`)
            continue
        end

        local loaded: { Instance } = result
        local first: Instance = loaded[1]:GetChildren()[1]
        local read: boolean, values: string = pcall(probe.read, first)
        note(`{probe.words}: loaded; {first.ClassName} reads {if read then values else `nothing: {values}`}; tags {table.concat(first:GetTags(), ", ")}`)

        local saved: buffer = serializationService:SerializeInstancesAsync(loaded)
        for _, line in string.split(server.post(`/forms?{probe.words}`, saved), "\n") do
            note(`  {line}`)
        end

        local reloaded: { Instance } = serializationService:DeserializeInstancesAsync(saved)
        local savedAgain: buffer = serializationService:SerializeInstancesAsync(reloaded)
        note(`  loading the saved bytes and saving again gives {if buffer.tostring(savedAgain) == buffer.tostring(saved) then "the same bytes" else "different bytes"}`)

        destroy(loaded)
        destroy(reloaded)
    end
end
