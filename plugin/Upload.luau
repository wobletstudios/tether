--!strict
local serializationService = game:GetService("SerializationService")

local binding = require("./Binding")
local neverSynced = require("./NeverSynced")
local runs = require("./Runs")
local scheduler = require("./Scheduler")
local shallow = require("./Shallow")
local walk = require("./Walk")

local DESTROY: number = 0
local MOST_INSTANCES: number = 8000
local NO_PIECE: number = -1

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

type Piece = {
    instance: Instance,
    serialized: Instance,
    alone: boolean,
    size: number,
}

local function isJoint(instance: Instance): boolean
    return instance:IsA("JointInstance") or instance:IsA("Constraint")
end

type Reference = { property: string, target: Instance }

local function referenced(instance: Instance, refs: { [string]: { string } }): { Reference }
    local found: { Reference } = {}
    for _, property in refs[instance.ClassName] or {} do
        local read: boolean, target: any = pcall(function(): any
            return (instance :: any)[property]
        end)
        if read and typeof(target) == "Instance" then
            table.insert(found, { property = property, target = target })
        end
    end

    return found
end

local function cut(
    roots: { Instance },
    childrenOf: { [Instance]: { Instance } },
    sizes: { [Instance]: number },
    whole: { [Instance]: boolean }
): { Piece }
    local pieces: { Piece } = {}
    local function split(instance: Instance): ()
        local size: number = sizes[instance]
        local copy: Instance? = if size > MOST_INSTANCES and not whole[instance] then shallow.copy(instance) else nil
        if copy == nil then
            table.insert(pieces, { instance = instance, serialized = instance, alone = false, size = size })
            return
        end
        table.insert(pieces, { instance = instance, serialized = copy, alone = true, size = 1 })
        scheduler.breathe()
        for _, child in childrenOf[instance] or {} do
            split(child)
        end
    end
    for _, root in roots do
        split(root)
    end

    return pieces
end

-- Studio keeps a reference only between instances serialized in the same call, and leaves a
-- joint or constraint out entirely when an instance it joins is not in the call. What is sent
-- goes in segments of at most MOST_INSTANCES, one call each, with every joint in the segment of
-- what it joins; a reference a segment does not carry is sent apart: by place when its target is
-- not sent, by position when it is.
function upload.fetch(asked: any, walks: Walks, refs: { [string]: { string } }): Fetched
    local sent: { Instance } = {}
    local isSent: { [Instance]: boolean } = {}
    scheduler.begin()
    for _, wanted in asked.wanted do
        local walked: { { Instance } } = walks[wanted.anchor] or {}
        local instances: { Instance } = walked[wanted.root + 1] or {}
        for place = wanted.from + 1, wanted.to do
            local instance: Instance? = instances[place]
            if instance ~= nil then
                table.insert(sent, instance)
                isSent[instance] = true
            end
            scheduler.breathe()
        end
    end

    local position: { [Instance]: number } = {}
    local roots: { Instance } = {}
    local childrenOf: { [Instance]: { Instance } } = {}
    local joints: { [Instance]: { Instance } } = {}
    local whole: { [Instance]: boolean } = {}
    for at, instance in sent do
        position[instance] = at - 1
        local parent: Instance? = instance.Parent
        if parent ~= nil and isSent[parent] then
            local children: { Instance }? = childrenOf[parent]
            if children == nil then
                childrenOf[parent] = { instance }
            else
                table.insert(children, instance)
            end
        else
            table.insert(roots, instance)
        end
        if isJoint(instance) then
            local targets: { Instance } = {}
            for _, reference in referenced(instance, refs) do
                if isSent[reference.target] then
                    table.insert(targets, reference.target)
                    whole[reference.target] = true
                end
            end
            joints[instance] = targets
        end
        scheduler.breathe()
    end
    local sizes: { [Instance]: number } = {}
    for at = #sent, 1, -1 do
        local instance: Instance = sent[at]
        local size: number = 1
        for _, child in childrenOf[instance] or {} do
            size += sizes[child]
        end
        sizes[instance] = size
        scheduler.breathe()
    end

    local pieces: { Piece } = cut(roots, childrenOf, sizes, whole)
    local pieceOf: { [Instance]: number } = {}
    for index, piece in pieces do
        if piece.alone then
            pieceOf[piece.instance] = index
        else
            local from: number = position[piece.instance] + 1
            for at = from, from + piece.size - 1 do
                pieceOf[sent[at]] = index
                scheduler.breathe()
            end
        end
    end
    local leader: { number } = {}
    for index in pieces do
        leader[index] = index
    end
    local function find(index: number): number
        while leader[index] ~= index do
            leader[index] = leader[leader[index]]
            index = leader[index]
        end
        return index
    end
    for joint, targets in joints do
        for _, target in targets do
            local one: number, other: number = find(pieceOf[joint]), find(pieceOf[target])
            if one ~= other then
                leader[math.max(one, other)] = math.min(one, other)
            end
            scheduler.breathe()
        end
    end
    local groups: { [number]: { number } } = {}
    local order: { number } = {}
    for index in pieces do
        local group: number = find(index)
        if groups[group] == nil then
            groups[group] = {}
            table.insert(order, group)
        end
        table.insert(groups[group], index)
        scheduler.breathe()
    end

    local segments: { { Piece } } = {}
    local wholeIn: { [Instance]: number } = {}
    local held: number = 0
    for _, group in order do
        local size: number = 0
        for _, index in groups[group] do
            size += pieces[index].size
        end
        if #segments == 0 or held + size > MOST_INSTANCES then
            table.insert(segments, {})
            held = 0
        end
        held += size
        for _, index in groups[group] do
            local piece: Piece = pieces[index]
            table.insert(segments[#segments], piece)
            if not piece.alone then
                local from: number = position[piece.instance] + 1
                for at = from, from + piece.size - 1 do
                    wholeIn[sent[at]] = #segments
                    scheduler.breathe()
                end
            end
        end
    end

    local outward: { any } = {}
    local across: { any } = {}
    local places: { [Instance]: Place }? = nil
    for at, instance in sent do
        for _, reference in referenced(instance, refs) do
            local property: string, target: Instance = reference.property, reference.target
            if isSent[target] then
                local segment: number? = wholeIn[instance]
                if segment == nil or wholeIn[target] ~= segment then
                    table.insert(across, { at = at - 1, property = property, to = position[target] })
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

    local parts: { buffer } = {}
    local lengths: { number } = {}
    local placed: { any } = {}
    local total: number = 0
    for _, segment in segments do
        local serialized: { Instance } = {}
        for _, piece in segment do
            table.insert(serialized, piece.serialized)
            local parent: Instance? = piece.instance.Parent
            table.insert(placed, {
                at = position[piece.instance],
                under = if parent ~= nil and isSent[parent] then position[parent] else NO_PIECE,
            })
        end
        local part: buffer = serializationService:SerializeInstancesAsync(serialized)
        table.insert(parts, part)
        table.insert(lengths, buffer.len(part))
        total += buffer.len(part)
        scheduler.breathe()
    end
    local payload: buffer? = nil
    if total > 0 then
        local joined: buffer = buffer.create(total)
        local at: number = 0
        for _, part in parts do
            buffer.copy(joined, at, part)
            at += buffer.len(part)
        end
        payload = joined
    end

    return {
        header = { type = "fetched", refs = outward, across = across, segments = lengths, pieces = placed },
        payload = payload,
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
