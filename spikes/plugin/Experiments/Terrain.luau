local runService = game:GetService("RunService")
local serializationService = game:GetService("SerializationService")

local server = require("../Server")

local FAR_BELOW: CFrame = CFrame.new(0, -4000, 0)
local BLOCK: Vector3 = Vector3.new(16, 16, 16)

local function serialized(terrain: Terrain, note: (line: string) -> ()): buffer?
    local accepted: boolean, result: any = pcall(function(): buffer
        return serializationService:SerializeInstancesAsync({ terrain })
    end)
    if not accepted then
        note(`serializing Terrain: {result}`)
        return nil
    end

    return result
end

return function(_arguments: { string }, note: (line: string) -> ()): ()
    local terrain: Terrain = workspace.Terrain

    local before: buffer? = serialized(terrain, note)
    if before then
        local dumped: any = server.dump(before)
        if dumped.error then
            note(`Terrain serializes to {buffer.len(before)} bytes, which rbx_binary cannot read: {dumped.error}`)
        else
            local names: { string } = {}
            for name in dumped.roots[1].properties do
                table.insert(names, name)
            end
            table.sort(names)
            note(`Terrain serializes to {buffer.len(before)} bytes; {#dumped.roots} root of class {dumped.roots[1].class}`)
            note(`  properties rbx_binary reads: {table.concat(names, ", ")}`)
            note(`  SmoothGrid: {dumped.roots[1].properties.SmoothGrid}`)
        end

        local loaded: boolean, result: any = pcall(function(): { Instance }
            return serializationService:DeserializeInstancesAsync(before)
        end)
        if loaded then
            local copy: Instance = result[1]
            local parented: boolean, problem: any = pcall(function(): ()
                copy.Parent = workspace
            end)
            note(`  deserializes to a {copy.ClassName}; parenting it under Workspace: {if parented then "works" else problem}`)
            pcall(copy.Destroy, copy)
        else
            note(`  deserializing it: {result}`)
        end
    end

    local heard: { string } = {}
    local changed: RBXScriptConnection = terrain.Changed:Connect(function(property: string): ()
        table.insert(heard, `Changed({property})`)
    end)
    local itemChanged: RBXScriptConnection = (game :: any).ItemChanged:Connect(function(instance: Instance, property: string): ()
        if instance == terrain then
            table.insert(heard, `ItemChanged({property})`)
        end
    end)

    terrain:FillBlock(FAR_BELOW, BLOCK, Enum.Material.Rock)
    for _ = 1, 4 do
        runService.Heartbeat:Wait()
    end
    note(`a voxel edit raised: {if #heard == 0 then "no signal" else table.concat(heard, ", ")}`)

    local after: buffer? = serialized(terrain, note)
    if before and after then
        note(`  serialized size went from {buffer.len(before)} to {buffer.len(after)} bytes`)
    end

    terrain:FillBlock(FAR_BELOW, BLOCK, Enum.Material.Air)
    changed:Disconnect()
    itemChanged:Disconnect()
end
