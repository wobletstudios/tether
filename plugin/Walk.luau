--!strict
local scheduler = require("./Scheduler")

export type Walked = {
    instances: { Instance },
    shape: { number },
}

local walk = {}

function walk.of(root: Instance, isLeftOut: (instance: Instance) -> boolean): Walked
    local instances: { Instance } = {}
    local shape: { number } = {}

    local function visit(instance: Instance): ()
        table.insert(instances, instance)
        local at: number = #instances
        scheduler.breathe()
        local kept: number = 0
        for _, child in instance:GetChildren() do
            if not isLeftOut(child) then
                kept += 1
                visit(child)
            end
        end
        shape[at] = kept
    end
    visit(root)

    return { instances = instances, shape = shape }
end

return walk
