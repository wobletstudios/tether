--!strict
local scheduler = require("../Scheduler")

export type Walked = {
    instances: { Instance },
    shape: { number },
}

-- Instances to send, a parent before everything of it that is sent, with what cutting them
-- into segments needs to know of each by its place in `instances`, counted from one.
export type Sent = {
    instances: { Instance },
    -- The place of the parent, for an instance whose parent is sent.
    parent: { [number]: number },
    -- How many sent instances the subtree at each place holds.
    size: { number },
    -- Places Studio would serialize something unsent with: one with a child that is not sent,
    -- and everything above it.
    apart: { [number]: boolean },
    -- Places of the instances whose class has reference properties.
    pointing: { number },
    -- Places of the instances the walks began at.
    tops: { number },
}

export type Taking = {
    refs: { [string]: { string } },
    isLeftOut: (child: Instance, class: string) -> boolean,
    took: (instance: Instance, at: number) -> (),
}

local walk = {}

function walk.nothing(): Sent
    return { instances = {}, parent = {}, size = {}, apart = {}, pointing = {}, tops = {} }
end

-- Adds `root` and everything below it that is not left out to `sent`, telling `took` of each
-- instance as it is reached.
function walk.into(sent: Sent, root: Instance, taking: Taking): ()
    local instances: { Instance } = sent.instances
    local parent: { [number]: number } = sent.parent
    local size: { number } = sent.size
    local apart: { [number]: boolean } = sent.apart
    local refs: { [string]: { string } } = taking.refs
    local isLeftOut: (child: Instance, class: string) -> boolean = taking.isLeftOut
    local took: (instance: Instance, at: number) -> () = taking.took

    local function visit(instance: Instance, class: string, above: number?): ()
        local at: number = #instances + 1
        instances[at] = instance
        if above ~= nil then
            parent[at] = above
        end
        if refs[class] ~= nil then
            table.insert(sent.pointing, at)
        end
        took(instance, at)
        scheduler.breathe()
        local held: number = 1
        for _, child in instance:GetChildren() do
            local childClass: string = child.ClassName
            if isLeftOut(child, childClass) then
                apart[at] = true
                continue
            end
            local childAt: number = #instances + 1
            visit(child, childClass, at)
            held += size[childAt]
            if apart[childAt] then
                apart[at] = true
            end
        end
        size[at] = held
    end
    table.insert(sent.tops, #instances + 1)
    visit(root, root.ClassName, nil)
end

export type Listed = {
    sent: Sent,
    at: { [Instance]: number },
}

-- Reads the same of instances already listed in the order walked, each subtree whole.
function walk.listed(instances: { Instance }, refs: { [string]: { string } }): Listed
    local at: { [Instance]: number } = {}
    for place, instance in instances do
        at[instance] = place
        scheduler.breathe()
    end
    local parent: { [number]: number } = {}
    local pointing: { number } = {}
    local tops: { number } = {}
    for place, instance in instances do
        local above: Instance? = instance.Parent
        local aboveAt: number? = if above ~= nil then at[above] else nil
        if aboveAt ~= nil then
            parent[place] = aboveAt
        else
            table.insert(tops, place)
        end
        if refs[instance.ClassName] ~= nil then
            table.insert(pointing, place)
        end
        scheduler.breathe()
    end
    local size: { number } = table.create(#instances, 1)
    for place = #instances, 1, -1 do
        local above: number? = parent[place]
        if above ~= nil then
            size[above] += size[place]
        end
        scheduler.breathe()
    end

    return {
        sent = { instances = instances, parent = parent, size = size, apart = {}, pointing = pointing, tops = tops },
        at = at,
    }
end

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
