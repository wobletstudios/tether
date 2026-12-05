local httpService = game:GetService("HttpService")
local serializationService = game:GetService("SerializationService")

local measure = require("../Measure")
local server = require("../Server")

local BATCHES: { number } = { 100, 1000 }

local function float32(value: number): number
    return (string.unpack("<f", string.pack("<f", value)))
end

local function bits(value: number): string
    local low: number, high: number = string.unpack("<I4I4", string.pack("<d", value))
    return `{high}:{low}`
end

local function copyChecks(note: (line: string) -> ()): ()
    local folder: Folder = Instance.new("Folder")
    folder.Name = "Source"
    folder:SetAttribute("Level", 7)
    folder:AddTag("Tagged")
    Instance.new("Folder").Parent = folder

    local script: Script = Instance.new("Script")
    script.Source = "return 1\n"

    local meshes: Instance = serializationService:DeserializeInstancesAsync(server.get("/generate.rbxm?mesh&MeshPart=1"))[1]
    local meshPart = meshes:GetChildren()[1] :: MeshPart

    local folderCopy: Instance = Instance.fromExisting(folder)
    note(
        `fromExisting: attribute kept = {folderCopy:GetAttribute("Level") == 7}, tag kept = {folderCopy:HasTag("Tagged")}, `
            .. `children = {#folderCopy:GetChildren()}`
    )

    local scriptCopy = Instance.fromExisting(script) :: Script
    note(`fromExisting: script source kept = {scriptCopy.Source == script.Source}`)

    local meshCopy = Instance.fromExisting(meshPart) :: MeshPart
    note(`fromExisting: MeshId on the original = "{meshPart.MeshId}", on the copy = "{meshCopy.MeshId}"`)

    folder.Archivable = false
    local copied: boolean, problem: any = pcall(Instance.fromExisting, folder)
    note(`fromExisting on a non-archivable instance: {if copied then "works" else problem}`)

    local dumped: any = server.dump(serializationService:SerializeInstancesAsync({ folderCopy, scriptCopy, meshCopy }))
    if dumped.error then
        note(`rbx_binary could not read the copies: {dumped.error}`)
    else
        local roots: { any } = dumped.roots
        note(`rbx_binary reads the folder copy's attributes as {roots[1].properties.Attributes} and tags as {roots[1].properties.Tags}`)
        note(`rbx_binary reads the script copy's source as {roots[2].properties.Source}`)
        note(`rbx_binary reads the mesh copy's MeshId as {roots[3].properties.MeshId}, MeshContent as {roots[3].properties.MeshContent}`)
    end
    for _, line in dumped.heard do
        note(line)
    end

    folder:Destroy()
    script:Destroy()
    meshes:Destroy()
end

local function batchCost(note: (line: string) -> ()): ()
    for _, count in BATCHES do
        local generated: Instance = serializationService:DeserializeInstancesAsync(server.get(`/generate.rbxm?Part={count}`))[1]
        local originals: { Instance } = generated:GetChildren()

        local copied = measure.run(function(): { Instance }
            local copies: { Instance } = {}
            for _, original in originals do
                table.insert(copies, Instance.fromExisting(original))
            end

            return copies
        end)
        local serialized = measure.run(function(): buffer
            return serializationService:SerializeInstancesAsync(copied.value)
        end)
        note(
            `{count} parts: copy {measure.describe(copied)}; serialize the copies {measure.describe(serialized)}, `
                .. `{buffer.len(serialized.value)} bytes`
        )

        generated:Destroy()
    end
end

local function jsonFloats(note: (line: string) -> ()): ()
    local values: { number } = {
        0.1,
        1 / 3,
        float32(0.1),
        float32(1 / 3),
        16777217,
        2 ^ 53 + 2,
        5e-324,
        1.7976931348623157e308,
        -0,
        123456.789,
    }

    local encoded: string = httpService:JSONEncode(values)
    local decoded: { number } = httpService:JSONDecode(encoded)
    local seen: { any } = server.json("/floats", encoded)

    local lost: { string } = {}
    for index, value in values do
        local low: number, high: number = string.unpack("<I4I4", string.pack("<d", value))
        local arrived: any = seen[index]
        if bits(decoded[index]) ~= bits(value) then
            table.insert(lost, `{value} changes through JSONDecode`)
        elseif type(arrived) ~= "table" or arrived[1] ~= low or arrived[2] ~= high then
            table.insert(lost, `{value} reaches the server as different bits`)
        end
    end
    note(`{#values - #lost} of {#values} floats are bit-identical through JSON, in Luau and on the server`)
    for _, line in lost do
        note(line)
    end

    for name, value in { nan = 0 / 0, infinity = math.huge, ["negative infinity"] = -math.huge } do
        local encodes: boolean, text: any = pcall(httpService.JSONEncode, httpService, { value })
        note(`JSONEncode of {name}: {if encodes then text else `error: {text}`}`)
    end
end

return function(_arguments: { string }, note: (line: string) -> ()): ()
    copyChecks(note)
    batchCost(note)
    jsonFloats(note)
end
