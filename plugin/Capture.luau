--!strict
local selection = game:GetService("Selection")
local serializationService = game:GetService("SerializationService")
local workspace = game:GetService("Workspace")

local binding = require("./Binding")
local expect = require("./Expect")
local ignored = require("./Ignored")
local neverSynced = require("./NeverSynced")
local scheduler = require("./Scheduler")
local shallow = require("./Shallow")
local terrain = require("./Terrain")

local SECONDS_BETWEEN_FLUSHES: number = 0.2
local PARENT: string = "Parent"
local TAG_SEPARATOR: string = "\0"

export type Setting = {
    refs: { [string]: { string } },
    send: (header: { [string]: any }, payload: buffer?) -> (),
    revision: () -> number,
}

local capture = {}

local dirty: { [Instance]: boolean } = {}
local fresh: { [Instance]: boolean } = {}
local leaving: { [Instance]: boolean } = {}
local arriving: { [Instance]: boolean } = {}
local anchors: { [Instance]: boolean } = {}
local watched: { [Instance]: { tags: string, attributes: RBXScriptConnection } } = {}

local connections: { RBXScriptConnection } = {}
local setting: Setting? = nil
local live: boolean = false
local awaiting: number? = nil
local inFlight: { header: { [string]: any }, payload: buffer? }? = nil
local whenAllSettled: (() -> ())? = nil
local sequence: number = 0
local nextProvisional: number = -1
local provisional: { [number]: Instance } = {}
local generation: number = 0

local function read(instance: Instance, property: string): any
    local found: boolean, value: any = pcall(function(): any
        return (instance :: any)[property]
    end)
    return if found then value else nil
end

local function tagsOf(instance: Instance): string
    return table.concat(instance:GetTags(), TAG_SEPARATOR)
end

local function watchSelection(): ()
    local selected: { [Instance]: boolean } = {}
    for _, instance in selection:Get() do
        selected[instance] = true
        if watched[instance] == nil and binding.id(instance) ~= nil then
            watched[instance] = {
                tags = tagsOf(instance),
                attributes = instance.AttributeChanged:Connect(function(): ()
                    dirty[instance] = true
                end),
            }
        end
    end
    for instance, watching in watched do
        if not selected[instance] then
            watching.attributes:Disconnect()
            watched[instance] = nil
        end
    end
end

local function isSynced(instance: Instance): boolean
    local parent: Instance? = instance.Parent
    return parent ~= nil and binding.id(parent) ~= nil and instance:IsDescendantOf(game)
end

local function takesRoot(instance: Instance, taken: { [Instance]: boolean }): boolean
    if neverSynced.is(instance) or binding.isLeftAlone(instance) then
        return false
    end
    local parent: Instance? = instance.Parent
    if parent == nil or not instance:IsDescendantOf(game) then
        return false
    end
    if binding.id(parent) ~= nil then
        return not binding.isLeftAlone(parent)
    end

    return taken[parent] == true
end

local function refsOf(instance: Instance, refs: { [string]: { string } }): { any }
    local pointed: { any } = {}
    local properties: { string }? = refs[instance.ClassName]
    if properties == nil then
        return pointed
    end
    for _, property in properties do
        local target: any = read(instance, property)
        local id: number? = if typeof(target) == "Instance" then binding.id(target) else nil
        local pair: { any } = { property, id or 0 }
        table.insert(pointed, pair)
    end

    return pointed
end

-- A move inside the place raises no DescendantAdded or DescendantRemoving on game, since the
-- instance never leaves it; only ItemChanged reports its new Parent.
local function reparented(instance: Instance): ()
    if binding.id(instance) ~= nil then
        leaving[instance] = true
        arriving[instance] = true
        return
    end
    fresh[instance] = true
    for _, descendant in instance:GetDescendants() do
        if binding.id(descendant) == nil then
            fresh[descendant] = true
        end
    end
end

local function noteWhatRaisesNoSignal(): boolean
    local checking: number = generation
    local liveTerrain: Terrain = workspace.Terrain
    if binding.id(liveTerrain) ~= nil and terrain.changed(liveTerrain) then
        if checking ~= generation then
            return false
        end
        dirty[liveTerrain] = true
    end
    for instance, watching in watched do
        local tags: string = tagsOf(instance)
        if tags ~= watching.tags then
            watching.tags = tags
            dirty[instance] = true
        end
    end

    return true
end

local function takeRemovals(): { number }
    local removed: { number } = {}
    local removedIds: { [number]: boolean } = {}
    local gone: { Instance } = {}
    for instance in leaving do
        local id: number? = binding.id(instance)
        if id ~= nil and not anchors[instance] and not isSynced(instance) then
            removedIds[id] = true
            table.insert(gone, instance)
        end
    end
    for _, instance in gone do
        local id: number = binding.id(instance) :: number
        local parent: number? = binding.parentId(instance)
        if parent == nil or not removedIds[parent] then
            table.insert(removed, id)
        end
    end
    for _, instance in gone do
        binding.unbind(instance)
        dirty[instance] = nil
        arriving[instance] = nil
        for _, descendant in instance:GetDescendants() do
            if binding.id(descendant) ~= nil then
                binding.unbind(descendant)
                dirty[descendant] = nil
                arriving[descendant] = nil
            end
        end
    end
    table.clear(leaving)

    return removed
end

type Additions = { added: { Instance }, taken: { [Instance]: boolean } }

local function takeAdditions(): Additions
    local taken: { [Instance]: boolean } = {}
    local added: { Instance } = {}
    local settling: boolean = true
    while settling do
        settling = false
        for instance in fresh do
            if not taken[instance] and binding.id(instance) == nil and takesRoot(instance, taken) then
                taken[instance] = true
                table.insert(added, instance)
                settling = true
            end
        end
    end
    table.clear(fresh)
    for _, instance in added do
        binding.bind(nextProvisional, instance)
        provisional[nextProvisional] = instance
        nextProvisional -= 1
    end

    return { added = added, taken = taken }
end

local function takeMoves(taken: { [Instance]: boolean }): { any }
    local moved: { any } = {}
    for instance in arriving do
        local id: number? = binding.id(instance)
        local parent: Instance? = instance.Parent
        local parentId: number? = if parent then binding.id(parent) else nil
        if id ~= nil and parentId ~= nil and not taken[instance] and not anchors[instance] then
            if binding.parentId(instance) ~= parentId then
                table.insert(moved, { id, parentId })
                binding.settle(instance)
            end
        end
    end
    table.clear(arriving)

    return moved
end

type Copied = { copies: { Instance }, made: { Instance }, listed: { any } }

local function copyChanged(added: { Instance }, refs: { [string]: { string } }): Copied
    local copies: { Instance } = {}
    local made: { Instance } = {}
    local listed: { any } = {}
    local function copy(instance: Instance, parentId: number?): ()
        local copied: Instance?
        -- A copy of the terrain is not known to keep its voxels, so the terrain itself is
        -- serialized, children and all; the CLI compares each copy alone.
        if instance:IsA("Terrain") then
            copied = instance
        else
            copied = shallow.copy(instance)
            if copied ~= nil then
                table.insert(made, copied)
            end
        end
        if copied == nil then
            return
        end
        table.insert(copies, copied)
        table.insert(listed, {
            id = binding.id(instance),
            parent = parentId,
            refs = refsOf(instance, refs),
        })
        scheduler.breathe()
    end
    for _, instance in added do
        local parent: Instance? = instance.Parent
        if parent ~= nil then
            binding.settle(instance)
            copy(instance, binding.id(parent))
        end
        dirty[instance] = nil
    end
    for instance in dirty do
        if binding.id(instance) ~= nil and not anchors[instance] and isSynced(instance) then
            copy(instance, nil)
        end
    end
    table.clear(dirty)

    return { copies = copies, made = made, listed = listed }
end

local function send(current: Setting, removed: { number }, moved: { any }, copied: Copied): ()
    sequence += 1
    awaiting = sequence
    local sending: number = generation
    local payload: buffer? = if #copied.copies > 0
        then serializationService:SerializeInstancesAsync(copied.copies)
        else nil
    for _, made in copied.made do
        made:Destroy()
    end
    if sending ~= generation then
        return
    end
    local header: { [string]: any } = {
        type = "change",
        base = current.revision(),
        seq = sequence,
        removed = removed,
        moved = moved,
        copies = copied.listed,
    }
    inFlight = { header = header, payload = payload }
    current.send(header, payload)
end

local function flush(): ()
    local current: Setting? = setting
    if current == nil or not live or awaiting ~= nil then
        return
    end
    if not noteWhatRaisesNoSignal() then
        return
    end
    if next(dirty) == nil and next(fresh) == nil and next(leaving) == nil and next(arriving) == nil then
        return
    end
    scheduler.begin()

    local removed: { number } = takeRemovals()
    local additions: Additions = takeAdditions()
    local moved: { any } = takeMoves(additions.taken)
    local copied: Copied = copyChanged(additions.added, current.refs)
    if #removed == 0 and #moved == 0 and #copied.listed == 0 then
        return
    end
    send(current, removed, moved, copied)
end

function capture.arm(given: Setting): ()
    capture.stop()
    setting = given
    generation += 1
    local armed: number = generation

    local itemChanged: RBXScriptSignal = (game :: any).ItemChanged
    table.insert(
        connections,
        itemChanged:Connect(function(instance: Instance, property: string): ()
            if ignored.change(instance, property) then
                return
            end
            if property == PARENT then
                if not expect.explains(instance, PARENT, instance.Parent) then
                    reparented(instance)
                end
                return
            end
            if expect.explains(instance, property, read(instance, property)) then
                return
            end
            dirty[instance] = true
        end)
    )
    table.insert(
        connections,
        game.DescendantAdded:Connect(function(instance: Instance): ()
            if binding.id(instance) == nil then
                fresh[instance] = true
            elseif not expect.explains(instance, PARENT, instance.Parent) then
                arriving[instance] = true
            end
        end)
    )
    table.insert(
        connections,
        game.DescendantRemoving:Connect(function(instance: Instance): ()
            if binding.id(instance) ~= nil then
                leaving[instance] = true
                arriving[instance] = true
            end
        end)
    )
    table.insert(connections, selection.SelectionChanged:Connect(watchSelection))

    task.spawn(function(): ()
        while armed == generation do
            task.wait(SECONDS_BETWEEN_FLUSHES)
            if armed == generation then
                flush()
            end
            local settledAll: (() -> ())? = whenAllSettled
            if armed == generation and live and awaiting == nil and settledAll ~= nil then
                whenAllSettled = nil
                settledAll()
            end
        end
    end)
end

function capture.go(fixed: { Instance }): ()
    table.clear(anchors)
    for _, anchor in fixed do
        anchors[anchor] = true
    end
    local liveTerrain: Terrain = workspace.Terrain
    if binding.id(liveTerrain) ~= nil then
        terrain.remember(liveTerrain)
    end
    live = true
    watchSelection()
end

function capture.settled(message: any): ()
    for _, pair in message.ids do
        local instance: Instance? = provisional[pair[1]]
        provisional[pair[1]] = nil
        if instance ~= nil and binding.id(instance) == pair[1] then
            if pair[2] > 0 then
                binding.bind(pair[2], instance)
            else
                binding.unbind(instance)
            end
        end
    end
    for _, pair in message.ids do
        local instance: Instance? = binding.instance(pair[2])
        if instance ~= nil then
            binding.settle(instance)
            for _, child in instance:GetChildren() do
                if binding.id(child) ~= nil then
                    binding.settle(child)
                end
            end
        end
    end
    if awaiting == message.seq then
        awaiting = nil
        inFlight = nil
    end
end

-- While the socket is down, changes keep collecting and nothing is sent; a change sent just
-- before it dropped stays in flight, since tether may or may not have received it.
function capture.pause(): ()
    live = false
end

function capture.awaiting(): number?
    return awaiting
end

-- Sends what collected while paused, first sending again the change in flight when tether never
-- received it, and calls `allSettled` once tether has answered everything.
function capture.resume(resend: boolean, allSettled: () -> ()): ()
    local current: Setting? = setting
    local pending = inFlight
    if resend and current ~= nil and pending ~= nil then
        current.send(pending.header, pending.payload)
    end
    whenAllSettled = allSettled
    live = true
end

function capture.stop(): ()
    generation += 1
    for _, connection in connections do
        connection:Disconnect()
    end
    table.clear(connections)
    for _, watching in watched do
        watching.attributes:Disconnect()
    end
    table.clear(watched)
    table.clear(dirty)
    table.clear(fresh)
    table.clear(leaving)
    table.clear(arriving)
    table.clear(anchors)
    table.clear(provisional)
    terrain.forget()
    setting = nil
    live = false
    awaiting = nil
    inFlight = nil
    whenAllSettled = nil
end

return capture
