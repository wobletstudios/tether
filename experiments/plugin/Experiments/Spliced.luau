local serializationService = game:GetService("SerializationService")

local built = require("./Built")
local grafts = require("../Grafts")
local server = require("../Server")

local OWN_BYTES: string = "saves as the file's own"
local REBUILT_BY_RBX_BINARY: { string } = { "ReplicatedStorage", "Grafts", "ThroughRbxBinary" }
local SPLICED_BESIDE_THE_REBUILT: string = "ReplicatedStorage/Grafts/Inner/"

local function at(path: { string }): Instance?
    local found: Instance? = game:GetService(path[1])
    for index = 2, #path do
        found = found and found:FindFirstChild(path[index])
    end
    return found
end

return function(arguments: { string }, note: (line: string) -> ()): ()
    local unremarkable: number = 0
    note("each spliced model in the opened place, saved by the engine and compared with its file:")
    for _, path in arguments do
        local names: { string } = string.split(path, "/")
        local name: string = names[#names]
        local found: Instance? = at(names)
        if not found then
            note(`  {path}: MISSING from the place`)
            continue
        end

        local compared: boolean, said: any = pcall(grafts.compare, name, server.get(`/graft?{name}`), found)
        local remarks: string = grafts.remarks(grafts.case(name), found)
        if compared and remarks == "" and string.find(said, OWN_BYTES, 1, true) == 1 then
            unremarkable += 1
        else
            note(`  {path}: {if compared then said else `could not be compared: {said}`}{remarks}`)
        end
    end
    note(`  {unremarkable} more saved as their file's own bytes, with nothing else to say`)

    local same: number = 0
    note("each spliced model against the copy rbx_binary rebuilt from the same file, both opened with the place:")
    for _, path in arguments do
        if string.find(path, SPLICED_BESIDE_THE_REBUILT, 1, true) ~= 1 then
            continue
        end
        local names: { string } = string.split(path, "/")
        local name: string = names[#names]
        local spliced: Instance? = at(names)
        local rebuilt: Instance? = at({ REBUILT_BY_RBX_BINARY[1], REBUILT_BY_RBX_BINARY[2], REBUILT_BY_RBX_BINARY[3], name })
        if not spliced or not rebuilt then
            note(`  {name}: MISSING`)
            continue
        end

        local fromSplice: buffer = serializationService:SerializeInstancesAsync({ spliced })
        local fromRbxBinary: buffer = serializationService:SerializeInstancesAsync({ rebuilt })
        if buffer.tostring(fromSplice) == buffer.tostring(fromRbxBinary) then
            same += 1
        else
            server.post(`/store?{name}Spliced`, fromSplice)
            server.post(`/store?{name}Rebuilt`, fromRbxBinary)
            note(`  {name}: the two save differently, {buffer.len(fromSplice)} bytes spliced and {buffer.len(fromRbxBinary)} rebuilt (both kept in out/edit)`)
        end
    end
    note(`  {same} save as the same bytes either way`)

    note("what rbx_binary wrote into the same place:")
    built(arguments, note)
end
