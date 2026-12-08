--!strict
local instances: { [number]: Instance } = {}
local ids: { [Instance]: number } = {}
local parents: { [Instance]: number } = setmetatable({}, { __mode = "k" }) :: any
local leftAlone: { [Instance]: boolean } = setmetatable({}, { __mode = "k" }) :: any
local bound: number = 0

local binding = {}

function binding.unbind(instance: Instance): number?
    local id: number? = ids[instance]
    if id == nil then
        return nil
    end
    ids[instance] = nil
    parents[instance] = nil
    if instances[id] == instance then
        instances[id] = nil
    end
    bound -= 1

    return id
end

function binding.bind(id: number, instance: Instance): ()
    local before: Instance? = instances[id]
    if before ~= nil and before ~= instance then
        binding.unbind(before)
    end
    if ids[instance] ~= nil then
        binding.unbind(instance)
    end
    instances[id] = instance
    ids[instance] = id
    bound += 1
end

-- Binds an instance that has no id to an id nothing is bound to.
function binding.bindNew(id: number, instance: Instance): ()
    instances[id] = instance
    ids[instance] = id
    bound += 1
end

-- Gives a bound instance another id and records the id of its parent.
function binding.rebind(instance: Instance, id: number, parent: number?): ()
    local before: Instance? = instances[id]
    if before ~= nil and before ~= instance then
        binding.unbind(before)
    end
    instances[ids[instance]] = nil
    instances[id] = instance
    ids[instance] = id
    parents[instance] = parent
end

function binding.id(instance: Instance): number?
    return ids[instance]
end

function binding.instance(id: number): Instance?
    return instances[id]
end

function binding.settle(instance: Instance): ()
    local parent: Instance? = instance.Parent
    if parent == nil then
        parents[instance] = nil
        return
    end
    parents[instance] = ids[parent]
end

function binding.parentId(instance: Instance): number?
    return parents[instance]
end

function binding.leaveAlone(instance: Instance): ()
    leftAlone[instance] = true
end

function binding.isLeftAlone(instance: Instance): boolean
    return leftAlone[instance] == true
end

function binding.count(): number
    return bound
end

function binding.clear(): ()
    table.clear(instances)
    table.clear(ids)
    table.clear(parents)
    table.clear(leftAlone)
    bound = 0
end

return binding
