--!strict
local serializationService = game:GetService("SerializationService")

local references = require("./References")
local scheduler = require("../Scheduler")
local shallow = require("./Shallow")
local walk = require("./Walk")

local MOST_INSTANCES: number = 8000
local MOST_INSTANCES_STARTED_A_FRAME: number = 32000

-- An instance the place already holds, sent again as `standIn`, a copy without its children.
export type Carrier = {
    instance: Instance,
    standIn: Instance,
}

export type Given = {
    sent: walk.Sent,
    -- The place in `sent` of an instance, when it is sent.
    placeOf: (instance: Instance) -> number?,
    carriers: { Carrier },
    refs: { [string]: { string } },
    -- The address of the parent of an instance whose parent is not sent, or 0.
    under: (instance: Instance) -> number,
}

-- A reference the bytes do not hold whose target is not in the delivery; `from` is a position.
export type Leaving = {
    from: number,
    property: string,
    target: Instance,
}

type Piece = {
    at: number,
    serialized: Instance,
    whole: boolean,
    held: number,
}

type Segment = {
    serialized: { Instance },
    placed: { any },
    held: number,
}

export type Packed = {
    count: number,
    segments: { Segment },
    refs: { any },
    leaving: { Leaving },
}

export type Delivery = {
    count: number,
    segments: { number },
    pieces: { any },
    refs: { any },
}

type Pointer = {
    from: number,
    found: { references.Reference },
    kept: boolean,
}

type Shape = {
    parent: { [number]: number },
    size: { number },
    apart: { [number]: boolean },
    whole: { [number]: boolean },
    detached: { number },
    pointing: { Pointer },
}

local segments = {}

segments.MOST_INSTANCES = MOST_INSTANCES

function segments.address(position: number): number
    return -1 - position
end

local function isJoint(instance: Instance): boolean
    return instance:IsA("JointInstance") or instance:IsA("Constraint")
end

local function shapeOf(given: Given): Shape
    local sent: walk.Sent = given.sent
    local pointing: { Pointer } = {}
    local whole: { [number]: boolean } = {}
    local detached: { number } = {}
    for _, at in sent.pointing do
        local instance: Instance = sent.instances[at]
        local found: { references.Reference } = references.of(instance, given.refs)
        if #found == 0 then
            continue
        end
        local pointer: Pointer = { from = at, found = found, kept = isJoint(instance) }
        table.insert(pointing, pointer)
        if not pointer.kept then
            continue
        end
        for _, reference in found do
            local targetAt: number? = given.placeOf(reference.target)
            if targetAt == nil or sent.apart[targetAt] then
                pointer.kept = false
            end
        end
        if pointer.kept then
            for _, reference in found do
                whole[given.placeOf(reference.target) :: number] = true
            end
        else
            table.insert(detached, at)
        end
        scheduler.breathe()
    end

    return {
        parent = sent.parent,
        size = sent.size,
        apart = sent.apart,
        whole = whole,
        detached = detached,
        pointing = pointing,
    }
end

local function firstAtOrAfter(sorted: { number }, wanted: number): number
    local low: number, high: number = 1, #sorted + 1
    while low < high do
        local middle: number = (low + high) // 2
        if sorted[middle] < wanted then
            low = middle + 1
        else
            high = middle
        end
    end

    return low
end

local function cut(sent: { Instance }, shape: Shape): { Piece }
    local pieces: { Piece } = {}
    local isDetached: { [number]: boolean } = {}
    for _, at in shape.detached do
        isDetached[at] = true
    end

    local split: (at: number) -> ()
    local function alone(at: number): boolean
        local copy: Instance? = shallow.copy(sent[at])
        if copy == nil then
            return false
        end
        table.insert(pieces, { at = at, serialized = copy, whole = false, held = 1 })
        scheduler.breathe()
        local child: number = at + 1
        local past: number = at + shape.size[at]
        while child < past do
            split(child)
            child += shape.size[child]
        end

        return true
    end
    function split(at: number): ()
        local fits: boolean = shape.size[at] <= MOST_INSTANCES or shape.whole[at] == true
        local goesWhole: boolean = fits and not shape.apart[at] and not isDetached[at]
        if not goesWhole and alone(at) then
            return
        end
        local piece: Piece = { at = at, serialized = sent[at], whole = true, held = shape.size[at] }
        table.insert(pieces, piece)
        local past: number = at + shape.size[at]
        local next: number = firstAtOrAfter(shape.detached, at + 1)
        while shape.detached[next] ~= nil and shape.detached[next] < past do
            local joint: number = shape.detached[next]
            piece.held -= shape.size[joint]
            split(joint)
            next = firstAtOrAfter(shape.detached, joint + shape.size[joint])
        end
    end

    local at: number = 1
    while at <= #sent do
        split(at)
        at += shape.size[at]
    end

    return pieces
end

local function holderOf(pieces: { Piece }, starts: { number }, shape: Shape, at: number): number
    local index: number = firstAtOrAfter(starts, at + 1) - 1
    while index > 1 do
        local piece: Piece = pieces[index]
        if piece.at == at or (piece.whole and at < piece.at + shape.size[piece.at]) then
            break
        end
        index -= 1
    end

    return index
end

local function grouped(
    pieces: { Piece },
    starts: { number },
    shape: Shape,
    placeOf: (instance: Instance) -> number?
): { { number } }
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
    for _, pointer in shape.pointing do
        if not pointer.kept then
            continue
        end
        for _, reference in pointer.found do
            local one: number = find(holderOf(pieces, starts, shape, pointer.from))
            local other: number = find(holderOf(pieces, starts, shape, placeOf(reference.target) :: number))
            if one ~= other then
                leader[math.max(one, other)] = math.min(one, other)
            end
        end
        scheduler.breathe()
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
    end

    return ordered
end

local function emptySegment(): Segment
    local serialized: { Instance } = {}
    local placed: { any } = {}

    return { serialized = serialized, placed = placed, held = 0 }
end

-- Cuts what is sent into segments of at most MOST_INSTANCES, each serialized in one call. An
-- instance goes whole, with everything below it, unless that is too large or Studio would
-- serialize something else with it; then a copy of it alone goes, and its children are cut the
-- same way. Studio keeps a reference only between instances of one call and leaves a joint or
-- constraint out, children and all, unless everything it joins is in the call: a joint whose
-- targets are all sent whole shares their segment, and any other goes as a copy with its
-- references listed apart, which Studio keeps.
function segments.pack(given: Given): Packed
    local sent: { Instance } = given.sent.instances
    local shape: Shape = shapeOf(given)
    local pieces: { Piece } = cut(sent, shape)
    local starts: { number } = {}
    for index, piece in pieces do
        starts[index] = piece.at
    end

    local packed: { Segment } = {}
    local segmentOf: { number } = {}
    local function place(piece: Piece, under: number): ()
        table.insert(packed[#packed].serialized, piece.serialized)
        table.insert(packed[#packed].placed, { at = piece.at - 1, under = under })
        packed[#packed].held += piece.held
    end
    local function open(size: number): ()
        if #packed == 0 or packed[#packed].held + size > MOST_INSTANCES then
            table.insert(packed, emptySegment())
        end
    end
    for _, group in grouped(pieces, starts, shape, given.placeOf) do
        local size: number = 0
        for _, index in group do
            size += pieces[index].held
        end
        open(size)
        for _, index in group do
            local piece: Piece = pieces[index]
            local above: number? = shape.parent[piece.at]
            segmentOf[index] = #packed
            place(piece, if above ~= nil then -above else given.under(sent[piece.at]))
        end
        scheduler.breathe()
    end

    local function wholeIn(at: number): number?
        local index: number = holderOf(pieces, starts, shape, at)
        return if pieces[index].whole then segmentOf[index] else nil
    end
    local refs: { any } = {}
    local leaving: { Leaving } = {}
    local function point(from: number, reference: references.Reference, carried: boolean): ()
        local targetAt: number? = given.placeOf(reference.target)
        if targetAt == nil then
            table.insert(leaving, { from = from, property = reference.property, target = reference.target })
            return
        end
        local held: number? = if carried then nil else wholeIn(from + 1)
        if held == nil or wholeIn(targetAt) ~= held then
            table.insert(refs, {
                from = segments.address(from),
                property = reference.property,
                to = segments.address(targetAt - 1),
            })
        end
    end
    for _, pointer in shape.pointing do
        for _, reference in pointer.found do
            point(pointer.from - 1, reference, false)
        end
        scheduler.breathe()
    end

    if #given.carriers > 0 then
        table.insert(packed, emptySegment())
    end
    for index, carrier in given.carriers do
        local at: number = #sent + index
        open(1)
        place({ at = at, serialized = carrier.standIn, whole = false, held = 1 }, 0)
        for _, reference in references.of(carrier.instance, given.refs) do
            point(at - 1, reference, true)
        end
        scheduler.breathe()
    end

    return {
        count = #sent + #given.carriers,
        segments = packed,
        refs = refs,
        leaving = leaving,
    }
end

-- Serializes each segment in a call of its own and hands the bytes to `deliver` in order. A call
-- does its work after it is made and resumes a frame later however little it did, so several are
-- started a frame, up to MOST_INSTANCES_STARTED_A_FRAME.
function segments.serialize(packed: Packed, deliver: (bytes: buffer, held: number) -> ()): Delivery
    local lengths: { number } = {}
    local pieces: { any } = {}
    local finished: { [number]: buffer } = {}
    local delivered: number = 0
    local problem: string? = nil
    local started: number = 0
    for index, segment in packed.segments do
        for _, placed in segment.placed do
            table.insert(pieces, placed)
        end
        if started > 0 and started + segment.held > MOST_INSTANCES_STARTED_A_FRAME then
            task.wait()
            started = 0
        end
        started += segment.held
        task.spawn(function(): ()
            local done: boolean, failure: any = pcall(function(): ()
                finished[index] = serializationService:SerializeInstancesAsync(segment.serialized)
                while finished[delivered + 1] ~= nil do
                    local next: buffer = finished[delivered + 1]
                    finished[delivered + 1] = nil
                    lengths[delivered + 1] = buffer.len(next)
                    deliver(next, packed.segments[delivered + 1].held)
                    delivered += 1
                end
            end)
            if not done then
                problem = tostring(failure)
            end
        end)
    end
    while delivered < #packed.segments and problem == nil do
        task.wait()
    end
    if problem ~= nil then
        error(problem, 0)
    end

    return { count = packed.count, segments = lengths, pieces = pieces, refs = packed.refs }
end

return segments
