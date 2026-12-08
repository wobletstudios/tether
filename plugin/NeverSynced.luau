--!strict
local workspace = game:GetService("Workspace")

local CLASSES_LEFT_OUT: { [string]: boolean } = {
    Terrain = true,
    StarterPlayerScripts = true,
    StarterCharacterScripts = true,
    TouchTransmitter = true,
}

local neverSynced = {}

function neverSynced.is(instance: Instance): boolean
    if not instance.Archivable or CLASSES_LEFT_OUT[instance.ClassName] then
        return true
    end
    if instance == workspace.CurrentCamera then
        return true
    end

    return false
end

-- The same answer as `is` for many instances in a row, given each one's class, reading the
-- camera once.
function neverSynced.rule(): (instance: Instance, class: string) -> boolean
    local camera: Camera? = workspace.CurrentCamera
    return function(instance: Instance, class: string): boolean
        return not instance.Archivable or CLASSES_LEFT_OUT[class] == true or instance == camera
    end
end

function neverSynced.isService(instance: Instance): boolean
    local found: boolean, service: Instance? = pcall(game.FindService, game, instance.ClassName)
    return found and service == instance
end

return neverSynced
