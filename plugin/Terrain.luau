--!strict
local serializationService = game:GetService("SerializationService")

-- Voxel edits and material colours raise no signal, so the terrain is serialized and compared
-- instead; checks are spaced so that serializing takes at most a twentieth of the time.
local SECONDS_BETWEEN_CHECKS: number = 1
local CHECK_SPACING_PER_SERIALIZE: number = 20

local terrain = {}

local last: string? = nil
local nextCheck: number = 0

local function serialized(live: Terrain): string
    local started: number = os.clock()
    local bytes: string = buffer.tostring(serializationService:SerializeInstancesAsync({ live }))
    local took: number = os.clock() - started
    nextCheck = os.clock() + math.max(SECONDS_BETWEEN_CHECKS, took * CHECK_SPACING_PER_SERIALIZE)

    return bytes
end

function terrain.changed(live: Terrain): boolean
    if os.clock() < nextCheck then
        return false
    end
    local bytes: string = serialized(live)
    local changed: boolean = bytes ~= last
    last = bytes

    return changed
end

function terrain.remember(live: Terrain): ()
    last = serialized(live)
end

function terrain.forget(): ()
    last = nil
    nextCheck = 0
end

function terrain.load(live: Terrain, copy: Terrain): ()
    local extents: Region3int16 = copy.MaxExtents
    local region: TerrainRegion = copy:CopyRegion(extents)
    live:Clear()
    live:PasteRegion(region, extents.Min, true)
    for _, material in Enum.Material:GetEnumItems() do
        local read: boolean, colour: any = pcall(copy.GetMaterialColor, copy, material)
        if read then
            pcall(live.SetMaterialColor, live, material, colour)
        end
    end
    terrain.remember(live)
end

return terrain
