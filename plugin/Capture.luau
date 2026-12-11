--!strict
local selection = game:GetService("Selection")
local workspace = game:GetService("Workspace")

local assemblies = require("./Assemblies")
local binding = require("./Binding")
local expect = require("./Expect")
local ignored = require("./Ignored")
local neverSynced = require("./NeverSynced")
local scheduler = require("./Scheduler")
local segments = require("./Packet/Segments")
local shallow = require("./Packet/Shallow")
local terrain = require("./Terrain")
local walk = require("./Packet/Walk")

local SECONDS_BETWEEN_FLUSHES: number = 0.2
local SECONDS_OF_WORK_A_FRAME: number = 0.008
local SECONDS_OF_SWEEPING_A_STEP: number = 0.004
local PARENT: string = "Parent"
local TAG_SEPARATOR: string = "\0"

export type Drain = {
    step: "walking" | "serializing" | "resolving",
    -- The instances walked so far, which is all of them once the walk is over.
    total: number,
    sent: number,
    since: number,
    finished: number?,
    walking: number,
    packing: number,
    serializing: number,
    waiting: number,
}

export type Setting = {
    refs: { [string]: { string } },
    send: (header: { [string]: any }, payload: buffer?) -> (),
    revision: () -> number,
    failed: (problem: string) -> (),
}

-- A change tether has not answered: what was sent, to send again if tether never received it,
-- and the instance at each position of its delivery, to bind when tether names their ids.
type Flight = {
    seq: number,
    parts: { buffer },
    header: { [string]: any },
    sent: walk.Sent,
    movedUnderSent: { Instance },
    sentAt: number,
}

local capture = {}

local dirty: { [Instance]: boolean } = {}
local moved: { [BasePart]: boolean } = {}
local fresh: { [Instance]: boolean } = {}
local leaving: { [Instance]: boolean } = {}
local arriving: { [Instance]: boolean } = {}
local anchors: { [Instance]: boolean } = {}
local watched: { [Instance]: { tags: string, attributes: RBXScriptConnection } } = {}

local connections: { RBXScriptConnection } = {}
local setting: Setting? = nil
local live: boolean = false
local awaiting: number? = nil
local inFlight: Flight? = nil
local whenAllSettled: (() -> ())? = nil
local sequence: number = 0
local generation: number = 0
local gathering: boolean = false
local disturbed: boolean = false
local drain: Drain? = nil
local joined: boolean = false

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

-- A new instance whose parent has no id is reached by the walk of whatever is above it, so only
-- the top of what was added is kept. Until the first sync has bound the place, a parent may get
-- its id after its child was added, so every new instance is kept.
local function mayStartAWalk(instance: Instance): boolean
    if not joined then
        return true
    end
    local parent: Instance? = instance.Parent
    return parent ~= nil and binding.id(parent) ~= nil
end

local function takesRoot(instance: Instance): boolean
    if neverSynced.is(instance) or neverSynced.isService(instance) or binding.isLeftAlone(instance) then
        return false
    end
    local parent: Instance? = instance.Parent
    if parent == nil or not instance:IsDescendantOf(game) then
        return false
    end

    return binding.id(parent) ~= nil and not binding.isLeftAlone(parent)
end

-- While a flush walks and serializes new instances, each is bound to the address of its
-- position. A change to where one of them is, or a new instance under one, means the bytes may
-- not hold what was walked, so the flush starts again.
local function noteWhatDisturbs(instance: Instance): ()
    if not gathering then
        return
    end
    local id: number? = binding.id(instance)
    local parent: Instance? = instance.Parent
    local parentId: number? = if parent ~= nil then binding.id(parent) else nil
    if (id ~= nil and id < 0) or (parentId ~= nil and parentId < 0) then
        disturbed = true
    end
end

-- A move inside the place raises no DescendantAdded or DescendantRemoving on game, since the
-- instance never leaves it; only ItemChanged reports its new Parent.
local function reparented(instance: Instance): ()
    noteWhatDisturbs(instance)
    if binding.id(instance) ~= nil then
        leaving[instance] = true
        arriving[instance] = true
        return
    end
    fresh[instance] = true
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
        if id ~= nil and id > 0 and not anchors[instance] and not isSynced(instance) then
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

-- Walks every new subtree whose parent is bound and binds each instance to the address of its
-- place, so that what happens to it before tether answers is still heard. A child that is
-- already bound, or never synced, is not sent.
local function takeAdditions(refs: { [string]: { string } }, walkedPastASegment: (count: number) -> ()): walk.Sent
    local arrived: { [Instance]: boolean } = fresh
    fresh = {}
    local isNeverSynced: (instance: Instance, class: string) -> boolean = neverSynced.rule()
    local sent: walk.Sent = walk.nothing()
    binding.abandon()
    local taking: walk.Taking = {
        refs = refs,
        isLeftOut = function(child: Instance, class: string): boolean
            return binding.id(child) ~= nil or isNeverSynced(child, class) or binding.isLeftAlone(child)
        end,
        took = function(instance: Instance, at: number): ()
            binding.bindNext(instance)
            if at > segments.MOST_INSTANCES then
                walkedPastASegment(at)
            end
        end,
    }
    for instance in arrived do
        if binding.id(instance) == nil and takesRoot(instance) then
            walk.into(sent, instance, taking)
        end
        scheduler.breathe()
    end

    return sent
end

local function placeOf(instance: Instance): number?
    local id: number? = binding.id(instance)
    return if id ~= nil and id < 0 then -id else nil
end

local function takeMoves(movedUnderSent: { Instance }): { any }
    local moved: { any } = {}
    for instance in arriving do
        local id: number? = binding.id(instance)
        local parent: Instance? = instance.Parent
        local parentId: number? = if parent then binding.id(parent) else nil
        local isMoved: boolean = id ~= nil and id > 0 and parentId ~= nil and not anchors[instance]
        if isMoved and binding.parentId(instance) ~= parentId then
            table.insert(moved, { id, parentId })
            binding.settle(instance)
            if (parentId :: number) < 0 then
                table.insert(movedUnderSent, instance)
            end
        end
    end
    table.clear(arriving)

    return moved
end

local function takeCarriers(): { segments.Carrier }
    local carriers: { segments.Carrier } = {}
    assemblies.spread(moved, assemblies.connectedInStudio, dirty)
    table.clear(moved)
    local changed: { [Instance]: boolean } = dirty
    dirty = {}
    for instance in changed do
        local id: number? = binding.id(instance)
        if id == nil or id < 0 or anchors[instance] or not isSynced(instance) then
            continue
        end
        -- A copy of the terrain is not known to keep its voxels, so the terrain itself is
        -- serialized, children and all; the CLI compares each copy alone.
        local standIn: Instance? = if instance:IsA("Terrain") then instance else shallow.copy(instance)
        if standIn ~= nil then
            table.insert(carriers, { instance = instance, standIn = standIn })
        end
        scheduler.breathe()
    end

    return carriers
end

local function putBack(additions: walk.Sent, carriers: { segments.Carrier }): ()
    binding.abandon()
    for _, top in additions.tops do
        fresh[additions.instances[top]] = true
    end
    for _, carrier in carriers do
        dirty[carrier.instance] = true
    end
end

local function parentAddress(instance: Instance): number
    local parent: Instance? = instance.Parent
    return (if parent ~= nil then binding.id(parent) else nil) or 0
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
    scheduler.begin(SECONDS_OF_WORK_A_FRAME)
    local sending: number = generation
    sequence += 1
    local seq: number = sequence

    gathering = true
    disturbed = false
    local walkingFrom: number = os.clock()
    local carriers: { segments.Carrier } = takeCarriers()
    local running: Drain? = nil
    local additions: walk.Sent = takeAdditions(current.refs, function(count: number): ()
        local started: Drain = running
            or {
                step = "walking",
                total = count,
                sent = 0,
                since = walkingFrom,
                walking = 0,
                packing = 0,
                serializing = 0,
                waiting = 0,
            }
        started.total = count
        running = started
        drain = started
    end)
    if running ~= nil then
        running.step = "serializing"
    end
    local packingFrom: number = os.clock()
    local packed: segments.Packed = segments.pack({
        sent = additions,
        placeOf = placeOf,
        carriers = carriers,
        refs = current.refs,
        under = parentAddress,
    })
    local serializingFrom: number = os.clock()
    local parts: { buffer } = {}
    local delivery: segments.Delivery = segments.serialize(packed, function(bytes: buffer, held: number): ()
        if sending ~= generation then
            return
        end
        table.insert(parts, bytes)
        current.send({ type = "part", seq = seq }, bytes)
        if running ~= nil then
            running.sent = math.min(running.total, running.sent + held)
        end
    end)
    gathering = false
    if sending ~= generation then
        return
    end
    if disturbed then
        if drain == running then
            drain = nil
        end
        putBack(additions, carriers)
        return
    end
    if running ~= nil then
        running.walking = packingFrom - walkingFrom
        running.packing = serializingFrom - packingFrom
        running.serializing = os.clock() - serializingFrom
        running.step = "resolving"
    end

    local removed: { number } = takeRemovals()
    local movedUnderSent: { Instance } = {}
    local moved: { any } = takeMoves(movedUnderSent)
    if #removed == 0 and #moved == 0 and packed.count == 0 then
        return
    end
    for _, left in packed.leaving do
        local id: number? = binding.id(left.target)
        if id ~= nil and id > 0 then
            table.insert(delivery.refs, { from = segments.address(left.from), property = left.property, to = id })
        end
    end
    local updated: { any } = {}
    for index, carrier in carriers do
        table.insert(updated, { id = binding.id(carrier.instance), carrier = #additions.instances + index - 1 })
    end
    local header: { [string]: any } = {
        type = "change",
        base = current.revision(),
        seq = seq,
        removed = removed,
        moved = moved,
        updated = updated,
        delivery = delivery,
    }
    awaiting = seq
    inFlight = {
        seq = seq,
        parts = parts,
        header = header,
        sent = additions,
        movedUnderSent = movedUnderSent,
        sentAt = os.clock(),
    }
    current.send(header, nil)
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
            if assemblies.isMove(instance, property) then
                moved[instance :: BasePart] = true
            end
        end)
    )
    table.insert(
        connections,
        game.DescendantAdded:Connect(function(instance: Instance): ()
            noteWhatDisturbs(instance)
            if binding.id(instance) == nil then
                if mayStartAWalk(instance) then
                    fresh[instance] = true
                end
            elseif not expect.explains(instance, PARENT, instance.Parent) then
                arriving[instance] = true
            end
        end)
    )
    table.insert(
        connections,
        game.DescendantRemoving:Connect(function(instance: Instance): ()
            noteWhatDisturbs(instance)
            if binding.id(instance) ~= nil then
                leaving[instance] = true
                arriving[instance] = true
            end
        end)
    )
    table.insert(connections, selection.SelectionChanged:Connect(watchSelection))

    local function step(): ()
        if armed == generation then
            flush()
        end
        local nothingWaits: boolean = next(dirty) == nil
            and next(fresh) == nil
            and next(leaving) == nil
            and next(arriving) == nil
        if armed == generation and awaiting == nil and nothingWaits then
            binding.sweep(SECONDS_OF_SWEEPING_A_STEP)
        end
        local settledAll: (() -> ())? = whenAllSettled
        if armed == generation and live and awaiting == nil and settledAll ~= nil then
            whenAllSettled = nil
            settledAll()
        end
    end

    -- A failed step may leave new instances bound to addresses tether never heard of, so the
    -- window reports the failure and leaves rather than look Live.
    task.spawn(function(): ()
        while armed == generation do
            task.wait(SECONDS_BETWEEN_FLUSHES)
            local stepped: boolean, problem: any = pcall(step)
            if not stepped then
                local current: Setting? = setting
                if armed == generation and current ~= nil then
                    current.failed(tostring(problem))
                end
                return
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
    joined = true
    watchSelection()
end

-- Binds each instance of the answered change to the id tether gave its position; zero means
-- tether did not take it.
function capture.settled(message: any): ()
    local flight: Flight? = inFlight
    if flight == nil or flight.seq ~= message.seq then
        return
    end
    local settling: number = generation
    scheduler.begin(SECONDS_OF_WORK_A_FRAME)
    local sent: { Instance } = flight.sent.instances
    local parentAt: { [number]: number } = flight.sent.parent
    local at: number = 0
    for index = 1, #message.ids, 2 do
        local start: number, count: number = message.ids[index], message.ids[index + 1]
        for step = 0, count - 1 do
            at += 1
            local instance: Instance? = sent[at]
            if instance ~= nil and binding.id(instance) == -at then
                if start > 0 then
                    local above: number? = parentAt[at]
                    local parent: Instance? = if above ~= nil then sent[above] else instance.Parent
                    binding.rebind(instance, start + step, if parent ~= nil then binding.id(parent) else nil)
                else
                    binding.unbind(instance)
                end
            end
            scheduler.breathe()
            if settling ~= generation then
                return
            end
        end
    end
    for _, instance in flight.movedUnderSent do
        if binding.id(instance) ~= nil then
            binding.settle(instance)
        end
    end
    awaiting = nil
    inFlight = nil
    local running: Drain? = drain
    if running ~= nil and running.finished == nil then
        running.waiting = os.clock() - flight.sentAt
        running.finished = os.clock()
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

-- A drain runs from the walk of an addition larger than a segment until tether has answered it,
-- so the window does not show Live while a large drop is still being sent. The last one stays
-- readable once finished, so its total can be shown.
function capture.drain(): Drain?
    return drain
end

function capture.isDraining(): boolean
    local running: Drain? = drain
    return running ~= nil and running.finished == nil
end

-- Sends what collected while paused, first sending again the change in flight when tether never
-- received it, and calls `allSettled` once tether has answered everything.
function capture.resume(resend: boolean, allSettled: () -> ()): ()
    local current: Setting? = setting
    local flight: Flight? = inFlight
    if resend and current ~= nil and flight ~= nil then
        for _, part in flight.parts do
            current.send({ type = "part", seq = flight.seq }, part)
        end
        current.send(flight.header, nil)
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
    table.clear(moved)
    table.clear(fresh)
    table.clear(leaving)
    table.clear(arriving)
    table.clear(anchors)
    terrain.forget()
    setting = nil
    live = false
    joined = false
    awaiting = nil
    inFlight = nil
    whenAllSettled = nil
    gathering = false
    disturbed = false
    drain = nil
end

return capture
