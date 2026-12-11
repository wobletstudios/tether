--!strict
-- When a part moves, the engine moves every part jointed to it without raising `ItemChanged` for
-- them, so capture reads the whole assembly of each moved part again.
local assemblies = {}

local MOVES: { [string]: boolean } = {
    CFrame = true,
    Position = true,
    Orientation = true,
    Rotation = true,
}

function assemblies.isMove(instance: Instance, property: string): boolean
    return MOVES[property] == true and instance:IsA("BasePart")
end

function assemblies.spread(
    moved: { [BasePart]: boolean },
    connected: (part: BasePart) -> { BasePart },
    into: { [Instance]: boolean }
): ()
    local reached: { [BasePart]: boolean } = {}
    for part in moved do
        if reached[part] then
            continue
        end
        reached[part] = true
        into[part] = true
        for _, other in connected(part) do
            reached[other] = true
            into[other] = true
        end
    end
end

function assemblies.connectedInStudio(part: BasePart): { BasePart }
    local found: boolean, parts: any = pcall(part.GetConnectedParts, part, true)
    return if found then parts else {}
end

return assemblies
