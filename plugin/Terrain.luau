--!strict
local terrain = {}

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
end

return terrain
