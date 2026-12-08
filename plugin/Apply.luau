--!strict
local scriptEditorService = game:GetService("ScriptEditorService")
local serializationService = game:GetService("SerializationService")

local binding = require("./Binding")
local expect = require("./Expect")
local runs = require("./Wire/Runs")
local scheduler = require("./Scheduler")
local terrain = require("./Terrain")
local values = require("./Wire/Values")
local walk = require("./Packet/Walk")

local SOURCE: string = "Source"
local PARENT: string = "Parent"
local NAME: string = "Name"
local ATTRIBUTES: string = "Attributes"

export type Overwritten = { before: string, after: string }

export type Outcome = {
    failed: { string },
    sources: { [LuaSourceContainer]: Overwritten },
}

local apply = {}

local function keepsEverything(_instance: Instance): boolean
    return false
end

local function set(instance: Instance, property: string, value: any, failed: { string }): ()
    local held: boolean, before: any = pcall(function(): any
        return (instance :: any)[property]
    end)
    if held and before == value then
        return
    end
    local wrote: boolean = pcall(function(): ()
        (instance :: any)[property] = value
    end)
    if not wrote then
        table.insert(failed, `{instance:GetFullName()}.{property}`)
        return
    end

    local read: boolean, now: any = pcall(function(): any
        return (instance :: any)[property]
    end)
    expect.wrote(instance, property, if read then now else value)
end

local function setSource(instance: Instance, source: string, failed: { string }): ()
    expect.wrote(instance, SOURCE, source)
    local updated: boolean = pcall(function(): ()
        scriptEditorService:UpdateSourceAsync(instance :: LuaSourceContainer, function(): string
            return source
        end)
    end)
    if not updated then
        set(instance, SOURCE, source, failed)
    end
end

local function setTags(instance: Instance, tags: { string }): ()
    local wanted: { [string]: boolean } = {}
    for _, tag in tags do
        wanted[tag] = true
        if not instance:HasTag(tag) then
            instance:AddTag(tag)
        end
    end
    for _, tag in instance:GetTags() do
        if not wanted[tag] then
            instance:RemoveTag(tag)
        end
    end
end

local function replaceAttributes(instance: Instance, wanted: { [string]: any }, failed: { string }): ()
    for name, value in wanted do
        if not pcall(instance.SetAttribute, instance, name, value) then
            table.insert(failed, `{instance:GetFullName()} attribute {name}`)
        end
    end
    for name in instance:GetAttributes() do
        if wanted[name] == nil then
            instance:SetAttribute(name, nil)
        end
    end
end

local function setAttributes(instance: Instance, attributes: { [string]: any }, failed: { string }): ()
    local wanted: { [string]: any } = {}
    for name, tagged in attributes do
        local decoded = values.decode(tagged)
        if decoded.known then
            wanted[name] = decoded.value
        else
            wanted[name] = instance:GetAttribute(name)
            table.insert(failed, `{instance:GetFullName()} attribute {name}`)
        end
    end
    replaceAttributes(instance, wanted, failed)
end

local function replace(old: Instance, new: Instance, id: number): ()
    for _, child in old:GetChildren() do
        expect.wrote(child, PARENT, new)
        child.Parent = new
    end
    binding.bind(id, new)
    new.Parent = old.Parent
    binding.settle(new)
    old.Parent = nil
end

local function unbindBelow(instance: Instance): ()
    binding.unbind(instance)
    for _, descendant in instance:GetDescendants() do
        binding.unbind(descendant)
    end
end

local function deserialized(header: any, payload: buffer?): { Instance }
    local roots: { Instance } = {}
    local at: number = 0
    for _, length in header.delivery.segments do
        if payload == nil then
            break
        end
        local segment: buffer = buffer.create(length)
        buffer.copy(segment, 0, payload, at, length)
        at += length
        for _, root in serializationService:DeserializeInstancesAsync(segment) do
            table.insert(roots, root)
        end
        scheduler.breathe()
    end

    return roots
end

type Waiting = { root: Instance, under: number, instances: { Instance } }

-- The instances a patch delivered, by position counted from one, and those among them that
-- wait to be parented.
type Delivered = { at: { [number]: Instance }, waiting: { Waiting } }

local function found(delivered: Delivered, address: number): Instance?
    if address > 0 then
        return binding.instance(address)
    end

    return delivered.at[-address]
end

local function bindDelivered(header: any, roots: { Instance }, failed: { string }): Delivered
    local carries: { [number]: boolean } = {}
    for _, updated in header.updated do
        if updated.carrier ~= nil then
            carries[updated.carrier] = true
        end
    end
    local ids: { number } = runs.expand(header.ids)
    local delivered: Delivered = { at = {}, waiting = {} }
    for index, piece in header.delivery.pieces do
        local root: Instance? = roots[index]
        if root == nil then
            table.insert(failed, `an instance under {piece.under} did not arrive`)
            continue
        end
        if carries[piece.at] then
            delivered.at[piece.at + 1] = root
            continue
        end
        local below = walk.of(root, keepsEverything)
        for offset, arrived in below.instances do
            local id: number? = ids[piece.at + offset]
            delivered.at[piece.at + offset] = arrived
            if id ~= nil and id > 0 then
                binding.bind(id, arrived)
            end
        end
        table.insert(delivered.waiting, { root = root, under = piece.under, instances = below.instances })
    end

    return delivered
end

local function update(
    instance: Instance,
    updated: any,
    carrier: Instance?,
    failed: { string },
    sources: { [LuaSourceContainer]: Overwritten }
): ()
    if updated.name ~= nil then
        set(instance, NAME, updated.name, failed)
    end
    for property, tagged in updated.values or {} do
        local decoded = values.decode(tagged)
        if decoded.known then
            set(instance, property, decoded.value, failed)
        else
            table.insert(failed, `{instance:GetFullName()}.{property}`)
        end
    end
    if carrier ~= nil then
        for _, property in updated.carried or {} do
            if property == ATTRIBUTES then
                replaceAttributes(instance, carrier:GetAttributes(), failed)
                continue
            end
            local read: boolean, value: any = pcall(function(): any
                return (carrier :: any)[property]
            end)
            if read then
                set(instance, property, value, failed)
            else
                table.insert(failed, `{instance:GetFullName()}.{property}`)
            end
        end
    end
    if updated.source ~= nil then
        local script: LuaSourceContainer = instance :: LuaSourceContainer
        local earlier: Overwritten? = sources[script]
        sources[script] = {
            before = if earlier ~= nil then earlier.before else (script :: any).Source,
            after = updated.source,
        }
        setSource(instance, updated.source, failed)
    end
    if updated.tags ~= nil then
        setTags(instance, updated.tags)
    end
    if updated.attributes ~= nil then
        setAttributes(instance, updated.attributes, failed)
    end
end

local function updateAll(
    header: any,
    delivered: Delivered,
    failed: { string },
    sources: { [LuaSourceContainer]: Overwritten }
): ()
    for _, updated in header.updated do
        local instance: Instance? = binding.instance(updated.id)
        if instance == nil then
            continue
        end
        local carrier: Instance? = if updated.carrier ~= nil then delivered.at[updated.carrier + 1] else nil
        if updated.replace and carrier ~= nil then
            -- Studio holds exactly one terrain and cannot make or reparent another, so a
            -- replacement is pasted into it and its other properties are set as usual.
            if instance:IsA("Terrain") and carrier:IsA("Terrain") then
                terrain.load(instance, carrier)
            else
                replace(instance, carrier, updated.id)
                continue
            end
        end
        update(instance, updated, carrier, failed, sources)
        scheduler.breathe()
    end
end

local function moveAll(header: any, failed: { string }): ()
    for _, moved in header.moved do
        local instance: Instance? = binding.instance(moved[1])
        local parent: Instance? = binding.instance(moved[2])
        if instance ~= nil and parent ~= nil then
            set(instance, PARENT, parent, failed)
            binding.settle(instance)
        end
    end
end

local function parentDelivered(delivered: Delivered, failed: { string }): ()
    for _, added in delivered.waiting do
        local parent: Instance? = found(delivered, added.under)
        if parent == nil then
            unbindBelow(added.root)
            table.insert(failed, `the parent of {added.root.Name} is not in this place`)
            continue
        end
        added.root.Parent = parent
        for _, instance in added.instances do
            binding.settle(instance)
        end
        scheduler.breathe()
    end
end

local function pointAll(header: any, delivered: Delivered, failed: { string }): ()
    for _, pointed in header.delivery.refs do
        local instance: Instance? = found(delivered, pointed.from)
        if instance ~= nil then
            set(instance, pointed.property, found(delivered, pointed.to), failed)
        end
    end
end

local function removeAll(header: any): ()
    for _, id in header.removed do
        local instance: Instance? = binding.instance(id)
        if instance ~= nil then
            unbindBelow(instance)
            pcall(function(): ()
                instance.Parent = nil
            end)
        end
        scheduler.breathe()
    end
end

function apply.patch(header: any, payload: buffer?): Outcome
    local failed: { string } = {}
    local sources: { [LuaSourceContainer]: Overwritten } = {}
    scheduler.begin()

    local roots: { Instance } = deserialized(header, payload)
    local delivered: Delivered = bindDelivered(header, roots, failed)
    updateAll(header, delivered, failed, sources)
    moveAll(header, failed)
    parentDelivered(delivered, failed)
    pointAll(header, delivered, failed)
    removeAll(header)

    return { failed = failed, sources = sources }
end

return apply
