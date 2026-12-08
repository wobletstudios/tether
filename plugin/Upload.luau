--!strict
local binding = require("./Binding")
local neverSynced = require("./NeverSynced")
local references = require("./References")
local runs = require("./Runs")
local scheduler = require("./Scheduler")
local segments = require("./Segments")
local walk = require("./Walk")

local DESTROY: number = 0

export type Walks = { [number]: { { Instance } } }

export type Pulled = {
    header: { [string]: any },
    walks: Walks,
    anchors: { Instance },
}

export type Fetched = {
    header: { [string]: any },
    payload: buffer?,
}

type Place = { anchor: number, root: number, place: number }

local upload = {}

local function resolved(path: { any }): Instance?
    local at: Instance = game
    for _, step in path do
        local below: Instance?
        if at == game then
            local found: boolean, service: any = pcall(game.GetService, game, step.class)
            below = if found then service else game:FindFirstChild(step.name)
        else
            below = at:FindFirstChildOfClass(step.class) or at:FindFirstChild(step.name)
        end
        if below == nil then
            return nil
        end
        at = below
    end

    return at
end

function upload.pull(asked: any): Pulled
    local listedAnchors: { any } = {}
    local walks: Walks = {}
    local anchors: { Instance } = {}
    scheduler.begin()

    for _, anchor in asked.anchors do
        local instance: Instance? = resolved(anchor.path)
        local listed: { any } = {}
        local walked: { { Instance } } = {}
        if instance ~= nil then
            binding.bind(anchor.id, instance)
            table.insert(anchors, instance)
            local named: { [string]: boolean } = {}
            for _, name in anchor.names do
                named[name] = true
            end
            for _, child in instance:GetChildren() do
                local isSyncedTerrain: boolean = anchor.terrain and child:IsA("Terrain")
                local leftOut: boolean = (neverSynced.is(child) and not isSyncedTerrain)
                    or neverSynced.isService(child)
                    or (anchor.open and not named[child.Name])
                if not leftOut then
                    local below = walk.of(child, neverSynced.is)
                    table.insert(listed, { name = child.Name, class = child.ClassName, shape = below.shape })
                    table.insert(walked, below.instances)
                end
            end
        end
        walks[anchor.id] = walked
        table.insert(listedAnchors, { id = anchor.id, found = instance ~= nil, roots = listed })
    end

    return {
        header = { type = "tree", anchors = listedAnchors },
        walks = walks,
        anchors = anchors,
    }
end

local function placesOf(walks: Walks): { [Instance]: Place }
    local places: { [Instance]: Place } = {}
    for anchor, walked in walks do
        for root, instances in walked do
            for place, instance in instances do
                places[instance] = { anchor = anchor, root = root - 1, place = place - 1 }
                scheduler.breathe()
            end
        end
    end

    return places
end

local function wantedOf(asked: any, walks: Walks): { Instance }
    local sent: { Instance } = {}
    for _, wanted in asked.wanted do
        local walked: { { Instance } } = walks[wanted.anchor] or {}
        local instances: { Instance } = walked[wanted.root + 1] or {}
        for place = wanted.from + 1, wanted.to do
            local instance: Instance? = instances[place]
            if instance ~= nil then
                table.insert(sent, instance)
            end
            scheduler.breathe()
        end
    end

    return sent
end

type Apart = { outward: { any }, across: { any } }

local function referencesApart(packed: segments.Packed, walks: Walks, refs: { [string]: { string } }): Apart
    local outward: { any } = {}
    local across: { any } = {}
    local places: { [Instance]: Place }? = nil
    for at, instance in packed.sent do
        for _, reference in references.of(instance, refs) do
            local property: string, target: Instance = reference.property, reference.target
            local targetAt: number? = packed.position[target]
            if targetAt ~= nil then
                local segment: number? = packed.wholeIn[instance]
                if segment == nil or packed.wholeIn[target] ~= segment then
                    table.insert(across, { at = at - 1, property = property, to = targetAt })
                end
                continue
            end
            places = places or placesOf(walks)
            local place: Place? = (places :: { [Instance]: Place })[target]
            if place ~= nil then
                table.insert(outward, {
                    at = at - 1,
                    property = property,
                    anchor = place.anchor,
                    root = place.root,
                    place = place.place,
                })
            end
        end
        scheduler.breathe()
    end

    return { outward = outward, across = across }
end

function upload.fetch(asked: any, walks: Walks, refs: { [string]: { string } }): Fetched
    scheduler.begin()
    local packed: segments.Packed = segments.pack(wantedOf(asked, walks), refs)
    local apart: Apart = referencesApart(packed, walks, refs)
    local serialized: segments.Serialized = segments.serialize(packed)

    return {
        header = {
            type = "fetched",
            refs = apart.outward,
            across = apart.across,
            segments = serialized.lengths,
            pieces = serialized.pieces,
        },
        payload = serialized.payload,
    }
end

function upload.bind(message: any, walks: Walks): ()
    scheduler.begin()
    for _, anchor in message.anchors do
        local walked: { { Instance } } = walks[anchor.id] or {}
        for index, folded in anchor.roots do
            local instances: { Instance } = walked[index] or {}
            local ids: { number } = runs.expand(folded)
            for at, id in ids do
                local instance: Instance? = instances[at]
                if instance == nil then
                    continue
                end
                if id > 0 then
                    binding.bind(id, instance)
                elseif id == DESTROY then
                    pcall(function(): ()
                        instance.Parent = nil
                    end)
                else
                    binding.leaveAlone(instance)
                end
                scheduler.breathe()
            end
            for at, id in ids do
                local bound: Instance? = instances[at]
                if id > 0 and bound ~= nil then
                    binding.settle(bound)
                end
                scheduler.breathe()
            end
        end
    end
end

return upload
