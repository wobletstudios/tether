local runService = game:GetService("RunService")
local serializationService = game:GetService("SerializationService")

local server = require("../Server")

local TIMES_SERIALIZED: number = 5
local STUDS_PER_CELL: number = 4
local SIDE_OF_A_GENERATED_TERRAIN: number = 512
local OTHER_WATER: Color3 = Color3.fromRGB(200, 40, 40)
local OTHER_GRASS: Color3 = Color3.fromRGB(40, 40, 200)

type Note = (line: string) -> ()

local function milliseconds(seconds: number): string
    return string.format("%.1f ms", seconds * 1000)
end

local function same(left: buffer, right: buffer): boolean
    return buffer.tostring(left) == buffer.tostring(right)
end

local function extents(region: Region3int16): string
    return `({region.Min}) to ({region.Max})`
end

local function resolved(path: string): Instance?
    local at: Instance = game
    for _, name in string.split(path, ".") do
        local below: Instance? = at:FindFirstChild(name)
        if below == nil then
            return nil
        end
        at = below
    end

    return at
end

local function attempt<Made>(what: string, note: Note, make: () -> Made): Made?
    local started: number = os.clock()
    local made: boolean, result: any = pcall(make)
    if not made then
        note(`{what}: {result}`)
        return nil
    end
    note(`{what}: works, {milliseconds(os.clock() - started)}`)

    return result
end

local function serialized(terrain: Terrain): buffer
    return serializationService:SerializeInstancesAsync({ terrain })
end

local function generate(terrain: Terrain): ()
    local side: number = SIDE_OF_A_GENERATED_TERRAIN
    terrain:FillBlock(CFrame.new(0, -32, 0), Vector3.new(side, 64, side), Enum.Material.Rock)
    terrain:FillBlock(CFrame.new(0, 4, 0), Vector3.new(side, 8, side), Enum.Material.Grass)
    terrain:FillBall(Vector3.new(0, 40, 0), 60, Enum.Material.Sandstone)
    terrain:FillBlock(CFrame.new(120, 12, 0) * CFrame.Angles(0.3, 0.4, 0), Vector3.new(80, 20, 80), Enum.Material.Water)
    terrain:FillWedge(CFrame.new(-120, 20, 60), Vector3.new(40, 40, 40), Enum.Material.Slate)
end

local function compared(what: string, expected: buffer, actual: buffer, note: Note): ()
    if same(expected, actual) then
        note(`{what}: the same {buffer.len(actual)} bytes`)
        return
    end

    local wanted: any = server.dump(expected).roots[1].properties
    local got: any = server.dump(actual).roots[1].properties
    local differing: { string } = {}
    for name, value in wanted do
        if got[name] ~= value then
            table.insert(differing, name)
        end
    end
    for name in got do
        if wanted[name] == nil then
            table.insert(differing, name)
        end
    end
    table.sort(differing)
    note(
        `{what}: {buffer.len(expected)} bytes became {buffer.len(actual)}; properties that differ: {if #differing
                == 0
            then "none"
            else table.concat(differing, ", ")}`
    )
end

local function signalsRaisedBy(terrain: Terrain, change: () -> ()): string
    local heard: { string } = {}
    local changed: RBXScriptConnection = terrain.Changed:Connect(function(property: string): ()
        table.insert(heard, `Changed({property})`)
    end)
    local itemChanged: RBXScriptConnection = (game :: any).ItemChanged:Connect(function(instance: Instance, property: string): ()
        if instance == terrain then
            table.insert(heard, `ItemChanged({property})`)
        end
    end)
    change()
    for _ = 1, 4 do
        runService.Heartbeat:Wait()
    end
    changed:Disconnect()
    itemChanged:Disconnect()

    return if #heard == 0 then "no signal" else table.concat(heard, ", ")
end

return function(arguments: { string }, note: Note): ()
    local terrain: Terrain = workspace.Terrain
    if terrain:CountCells() > 0 then
        note(`the terrain already holds {terrain:CountCells()} cells; this experiment only runs on an empty one`)
        return
    end

    local from: string? = nil
    for _, argument in arguments do
        from = string.match(argument, "^region=(.+)$") or from
    end
    if from ~= nil then
        local saved: Instance? = resolved(from)
        if saved == nil or not saved:IsA("TerrainRegion") then
            note(`{from} is not a TerrainRegion in this place`)
            return
        end
        local size: Vector3int16 = saved.SizeInCells
        local corner: Vector3int16 = Vector3int16.new(-size.X // 2, -size.Y // 2, -size.Z // 2)
        terrain:PasteRegion(saved, corner, true)
        note(`pasted {from}, {size} cells`)
    else
        generate(terrain)
        note(`generated a terrain {SIDE_OF_A_GENERATED_TERRAIN} studs wide`)
    end
    runService.Heartbeat:Wait()
    note(`the terrain holds {terrain:CountCells()} cells; MaxExtents {extents(terrain.MaxExtents)}`)

    local original: buffer = serialized(terrain)
    local slowest: number = 0
    local total: number = 0
    local alwaysTheSame: boolean = true
    for _ = 1, TIMES_SERIALIZED do
        local started: number = os.clock()
        local again: buffer = serialized(terrain)
        local took: number = os.clock() - started
        slowest = math.max(slowest, took)
        total += took
        alwaysTheSame = alwaysTheSame and same(original, again)
    end
    note(
        `serializing it: {buffer.len(original)} bytes, {milliseconds(total / TIMES_SERIALIZED)} on average, {milliseconds(
            slowest
        )} at most; the same bytes every time: {alwaysTheSame}`
    )
    local started: number = os.clock()
    local _ = same(original, original)
    note(`comparing two serializations: {milliseconds(os.clock() - started)}`)

    local dumped: any = server.dump(original)
    if dumped.error then
        note(`rbx_binary cannot read it: {dumped.error}`)
    else
        for name, value in dumped.roots[1].properties do
            if #value > 80 then
                note(`  {name}: {string.sub(value, 1, 60)}... ({#value} characters shown)`)
            end
        end
        for _, line in dumped.heard do
            note(`  {line}`)
        end
    end

    note(`setting WaterColor raised: {signalsRaisedBy(terrain, function(): ()
        terrain.WaterColor = OTHER_WATER
    end)}`)
    note(`SetMaterialColor raised: {signalsRaisedBy(terrain, function(): ()
        terrain:SetMaterialColor(Enum.Material.Grass, OTHER_GRASS)
    end)}`)
    local recoloured: buffer = serialized(terrain)
    note(`after both, the serialization changed: {not same(original, recoloured)}`)

    local function load(what: string, bytes: buffer): ()
        note(what)
        local copies: { Instance }? = attempt("  deserializing", note, function(): { Instance }
            return serializationService:DeserializeInstancesAsync(bytes)
        end)
        if copies == nil then
            return
        end
        local copy: Terrain = copies[1] :: Terrain
        note(`  the copy holds {copy:CountCells()} cells; MaxExtents {extents(copy.MaxExtents)}`)
        note(
            `  the copy's WaterColor is the one set: {copy.WaterColor == OTHER_WATER}; its grass colour is the one set: {copy:GetMaterialColor(
                Enum.Material.Grass
            ) == OTHER_GRASS}`
        )

        local region: TerrainRegion? = attempt("  CopyRegion on the copy", note, function(): TerrainRegion
            return copy:CopyRegion(copy.MaxExtents)
        end)
        local read: any = attempt("  ReadVoxels on the copy", note, function(): any
            local low: Vector3 = Vector3.new(-32, -32, -32)
            local materials: any, occupancies: any =
                copy:ReadVoxels(Region3.new(low, low + Vector3.new(64, 64, 64)), STUDS_PER_CELL)
            local filled: number = 0
            for _, plane in occupancies do
                for _, row in plane do
                    for _, occupancy in row do
                        if occupancy > 0 then
                            filled += 1
                        end
                    end
                end
            end
            return { materials = materials, filled = filled }
        end)
        if read ~= nil then
            note(`    {read.filled} of 4096 cells around the origin are filled in the copy`)
        end

        if region ~= nil then
            note(`  the region is {region.SizeInCells} cells`)
            terrain:Clear()
            terrain.WaterColor = Color3.new(0, 0, 0)
            terrain:SetMaterialColor(Enum.Material.Grass, Color3.new(0, 0, 0))
            attempt("  PasteRegion into the live terrain", note, function(): ()
                terrain:PasteRegion(region, copy.MaxExtents.Min, true)
            end)
            terrain.WaterColor = copy.WaterColor
            for _, material in Enum.Material:GetEnumItems() do
                local read: boolean, colour: any = pcall(copy.GetMaterialColor, copy, material)
                if read then
                    terrain:SetMaterialColor(material, colour)
                end
            end
            runService.Heartbeat:Wait()
            note(`  the live terrain holds {terrain:CountCells()} cells; MaxExtents {extents(terrain.MaxExtents)}`)
            compared("  the live terrain, serialized again", recoloured, serialized(terrain), note)
            region:Destroy()
        end
        pcall(copy.Destroy, copy)
    end

    load("loading what Studio serialized:", recoloured)
    local rewritten: boolean, bytes: any = pcall(server.post, "/rewrite", recoloured)
    if rewritten then
        load("loading what rbx_binary wrote after reading it:", buffer.fromstring(bytes))
    else
        note(`rbx_binary rewriting it: {bytes}`)
    end

    terrain:Clear()
    local restored: Terrain = serializationService:DeserializeInstancesAsync(original)[1] :: Terrain
    terrain.WaterColor = restored.WaterColor
    terrain:SetMaterialColor(Enum.Material.Grass, restored:GetMaterialColor(Enum.Material.Grass))
    pcall(restored.Destroy, restored)
    note(`cleared the terrain again; it holds {terrain:CountCells()} cells`)
end
