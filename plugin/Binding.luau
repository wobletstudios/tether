--!strict
local IDS_SWEPT_BETWEEN_LOOKS_AT_THE_CLOCK: number = 1000

local settled: { [number]: Instance } = {}
local ids: { [Instance]: number } = {}
local parents: { [Instance]: number } = setmetatable({}, { __mode = "k" }) :: any
local leftAlone: { [Instance]: boolean } = setmetatable({}, { __mode = "k" }) :: any
local bound: number = 0

-- The ids tether gives are positive. Until it has, an instance has a negative id, given in
-- order from -1: `provisional[n]` is the instance with id -n, and only the first `given` are
-- alive. Abandoning them all is setting `given` to zero: what the tables still hold is dead and
-- reads as no id. Giving an id again takes it from whichever instance held it, so no instance
-- holds a dead id that is alive for another; the dead ids not given again, down to
-- -deadThrough, are left to `sweep`.
local provisional: { Instance } = {}
local given: number = 0
local deadThrough: number = 0
local boundBelowZero: number = 0

local binding = {}

local function forget(place: number): ()
    local instance: Instance? = provisional[place]
    if instance == nil then
        return
    end
    provisional[place] = nil
    if ids[instance] == -place then
        ids[instance] = nil
        parents[instance] = nil
    end
end

function binding.id(instance: Instance): number?
    local id: number? = ids[instance]
    if id == nil or id > 0 then
        return id
    end

    return if -id <= given then id else nil
end

function binding.instance(id: number): Instance?
    if id > 0 then
        return settled[id]
    end

    return if -id <= given then provisional[-id] else nil
end

function binding.unbind(instance: Instance): number?
    local id: number? = ids[instance]
    if id == nil then
        return nil
    end
    ids[instance] = nil
    parents[instance] = nil
    if id > 0 then
        if settled[id] == instance then
            settled[id] = nil
        end
        bound -= 1
        return id
    end
    if provisional[-id] == instance then
        provisional[-id] = nil
    end
    if -id > given then
        return nil
    end
    bound -= 1
    boundBelowZero -= 1

    return id
end

-- Binds an instance to an id tether gave.
function binding.bind(id: number, instance: Instance): ()
    assert(id > 0, "tether gives positive ids")
    local before: Instance? = settled[id]
    if before ~= nil and before ~= instance then
        binding.unbind(before)
    end
    binding.unbind(instance)
    settled[id] = instance
    ids[instance] = id
    bound += 1
end

-- Binds an instance that has no id to the next negative id, and returns that id.
function binding.bindNext(instance: Instance): number
    given += 1
    if provisional[given] ~= instance then
        forget(given)
    end
    provisional[given] = instance
    ids[instance] = -given
    bound += 1
    boundBelowZero += 1

    return -given
end

-- Gives an instance bound to a negative id the id tether gave it, and records its parent's.
function binding.rebind(instance: Instance, id: number, parent: number?): ()
    local before: Instance? = settled[id]
    if before ~= nil and before ~= instance then
        binding.unbind(before)
    end
    provisional[-ids[instance]] = nil
    boundBelowZero -= 1
    settled[id] = instance
    ids[instance] = id
    parents[instance] = parent
end

-- Takes the id from every instance bound to a negative one without visiting them, so that the
-- next is -1 again.
function binding.abandon(): ()
    if boundBelowZero > 0 then
        deadThrough = math.max(deadThrough, given)
    end
    given = 0
    bound -= boundBelowZero
    boundBelowZero = 0
end

-- Takes dead ids out of the tables for about the seconds given, and says whether any are left.
function binding.sweep(seconds: number): boolean
    local started: number = os.clock()
    while deadThrough > given do
        local last: number = math.max(given + 1, deadThrough - IDS_SWEPT_BETWEEN_LOOKS_AT_THE_CLOCK + 1)
        for place = deadThrough, last, -1 do
            forget(place)
        end
        deadThrough = last - 1
        if os.clock() - started > seconds then
            break
        end
    end

    return deadThrough > given
end

function binding.settle(instance: Instance): ()
    local parent: Instance? = instance.Parent
    if parent == nil then
        parents[instance] = nil
        return
    end
    parents[instance] = binding.id(parent)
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
    table.clear(settled)
    table.clear(provisional)
    table.clear(ids)
    table.clear(parents)
    table.clear(leftAlone)
    bound = 0
    given = 0
    deadThrough = 0
    boundBelowZero = 0
end

return binding
