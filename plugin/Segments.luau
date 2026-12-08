--!strict
local serializationService = game:GetService("SerializationService")

local references = require("./References")
local scheduler = require("./Scheduler")
local shallow = require("./Shallow")

local MOST_INSTANCES: number = 8000
local NO_PIECE: number = -1

type Piece = {
    instance: Instance,
    serialized: Instance,
    alone: boolean,
    size: number,
}

export type Packed = {
    sent: { Instance },
    position: { [Instance]: number },
    segments: { { Piece } },
    wholeIn: { [Instance]: number },
}

export type Serialized = {
    payload: buffer?,
    lengths: { number },
    pieces: { any },
}

type Shape = {
    roots: { Instance },
    childrenOf: { [Instance]: { Instance } },
    joints: { [Instance]: { Instance } },
    whole: { [Instance]: boolean },
}

local segments = {}

local function isJoint(instance: Instance): boolean
    return instance:IsA("JointInstance") or instance:IsA("Constraint")
end

local function shapeOf(sent: { Instance }, position: { [Instance]: number }, refs: { [string]: { string } }): Shape
    local roots: { Instance } = {}
    local childrenOf: { [Instance]: { Instance } } = {}
    local joints: { [Instance]: { Instance } } = {}
    local whole: { [Instance]: boolean } = {}
    for _, instance in sent do
        local parent: Instance? = instance.Parent
        if parent ~= nil and position[parent] ~= nil then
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
            for _, reference in references.of(instance, refs) do
                if position[reference.target] ~= nil then
                    table.insert(targets, reference.target)
                    whole[reference.target] = true
                end
            end
            joints[instance] = targets
        end
        scheduler.breathe()
    end

    return { roots = roots, childrenOf = childrenOf, joints = joints, whole = whole }
end

local function sizesOf(sent: { Instance }, childrenOf: { [Instance]: { Instance } }): { [Instance]: number }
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

    return sizes
end

local function cut(shape: Shape, sizes: { [Instance]: number }): { Piece }
    local pieces: { Piece } = {}
    local function split(instance: Instance): ()
        local size: number = sizes[instance]
        local copy: Instance? = if size > MOST_INSTANCES and not shape.whole[instance]
            then shallow.copy(instance)
            else nil
        if copy == nil then
            table.insert(pieces, { instance = instance, serialized = instance, alone = false, size = size })
            return
        end
        table.insert(pieces, { instance = instance, serialized = copy, alone = true, size = 1 })
        scheduler.breathe()
        for _, child in shape.childrenOf[instance] or {} do
            split(child)
        end
    end
    for _, root in shape.roots do
        split(root)
    end

    return pieces
end

local function jointGroups(
    pieces: { Piece },
    joints: { [Instance]: { Instance } },
    sent: { Instance },
    position: { [Instance]: number }
): { { number } }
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
    local ordered: { { number } } = {}
    for index in pieces do
        local group: number = find(index)
        if groups[group] == nil then
            groups[group] = {}
            table.insert(ordered, groups[group])
        end
        table.insert(groups[group], index)
        scheduler.breathe()
    end

    return ordered
end

-- Studio keeps a reference only between instances serialized in the same call, and leaves a
-- joint or constraint out entirely when an instance it joins is not in the call. What is sent
-- goes in segments of at most MOST_INSTANCES, one call each, with every joint in the segment of
-- what it joins; `wholeIn` says which segment carries an instance with its references.
function segments.pack(sent: { Instance }, refs: { [string]: { string } }): Packed
    local position: { [Instance]: number } = {}
    for at, instance in sent do
        position[instance] = at - 1
    end
    local shape: Shape = shapeOf(sent, position, refs)
    local pieces: { Piece } = cut(shape, sizesOf(sent, shape.childrenOf))

    local packed: { { Piece } } = {}
    local wholeIn: { [Instance]: number } = {}
    local held: number = 0
    for _, group in jointGroups(pieces, shape.joints, sent, position) do
        local size: number = 0
        for _, index in group do
            size += pieces[index].size
        end
        if #packed == 0 or held + size > MOST_INSTANCES then
            table.insert(packed, {})
            held = 0
        end
        held += size
        for _, index in group do
            local piece: Piece = pieces[index]
            table.insert(packed[#packed], piece)
            if not piece.alone then
                local from: number = position[piece.instance] + 1
                for at = from, from + piece.size - 1 do
                    wholeIn[sent[at]] = #packed
                    scheduler.breathe()
                end
            end
        end
    end

    return { sent = sent, position = position, segments = packed, wholeIn = wholeIn }
end

function segments.serialize(packed: Packed): Serialized
    local parts: { buffer } = {}
    local lengths: { number } = {}
    local placed: { any } = {}
    local total: number = 0
    for _, segment in packed.segments do
        local serialized: { Instance } = {}
        for _, piece in segment do
            table.insert(serialized, piece.serialized)
            local parent: Instance? = piece.instance.Parent
            local under: number? = if parent ~= nil then packed.position[parent] else nil
            table.insert(placed, { at = packed.position[piece.instance], under = under or NO_PIECE })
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

    return { payload = payload, lengths = lengths, pieces = placed }
end

return segments
