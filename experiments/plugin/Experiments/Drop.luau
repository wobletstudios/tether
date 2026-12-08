local runService = game:GetService("RunService")
local serializationService = game:GetService("SerializationService")

local server = require("../Server")

local SEGMENT_SIZES: { number } = { 2000, 8000, 32000, 128000 }
local STORED_SIZE: number = 8000
local FLAT_SAMPLE: number = 100000
local FLAT_BATCH: number = 8000

local function ms(seconds: number): string
    return string.format("%.0f ms", seconds * 1000)
end

local function timed<T>(work: () -> T): (T, number)
    local started: number = os.clock()
    local value: T = work()

    return value, os.clock() - started
end

local function sizesOf(root: Instance): { [Instance]: number }
    local sizes: { [Instance]: number } = {}
    local function visit(instance: Instance): number
        local size: number = 1
        for _, child in instance:GetChildren() do
            size += visit(child)
        end
        sizes[instance] = size

        return size
    end
    visit(root)

    return sizes
end

type Cut = { segments: { { Instance } }, copies: { Instance }, alone: number }

local function cut(root: Instance, sizes: { [Instance]: number }, most: number): Cut
    local segments: { { Instance } } = {}
    local copies: { Instance } = {}
    local held: number = most
    local function place(serialized: Instance, size: number): ()
        if held + size > most then
            local segment: { Instance } = {}
            table.insert(segments, segment)
            held = 0
        end
        held += size
        table.insert(segments[#segments], serialized)
    end
    local function split(instance: Instance): ()
        local size: number = sizes[instance]
        if size <= most then
            place(instance, size)
            return
        end
        local copy: Instance = Instance.fromExisting(instance)
        table.insert(copies, copy)
        place(copy, 1)
        for _, child in instance:GetChildren() do
            split(child)
        end
    end
    split(root)

    return { segments = segments, copies = copies, alone = #copies }
end

local function segmentChecks(root: Instance, sizes: { [Instance]: number }, note: (line: string) -> ()): ()
    local stored_already: boolean = false
    for _, most in SEGMENT_SIZES do
        local made: Cut, cutting: number = timed(function(): Cut
            return cut(root, sizes, most)
        end)
        local total: number, longest: number, bytes: number = 0, 0, 0
        local stored: number = 0
        for index, segment in made.segments do
            local payload: buffer, took: number = timed(function(): buffer
                return serializationService:SerializeInstancesAsync(segment)
            end)
            total += took
            longest = math.max(longest, took)
            bytes += buffer.len(payload)
            if most == STORED_SIZE and not stored_already then
                server.post(`/store?seg{most}n{index}`, payload)
                stored += 1
            end
        end
        for _, copy in made.copies do
            copy:Destroy()
        end
        note(
            string.format(
                "segments of %d: cut in %s (%d instances sent alone), %d calls, %s in all, longest call %s, %.1f MB%s",
                most,
                ms(cutting),
                made.alone,
                #made.segments,
                ms(total),
                ms(longest),
                bytes / 1e6,
                if stored > 0 then `, {stored} segments stored` else ""
            )
        )
    end
end

local function togetherChecks(root: Instance, sizes: { [Instance]: number }, note: (line: string) -> ()): ()
    local made: Cut = cut(root, sizes, STORED_SIZE)
    for _, together in { 1, 2, 4, 8, 16, #made.segments } do
        local frames: number = 0
        local counting: RBXScriptConnection = runService.Heartbeat:Connect(function(): ()
            frames += 1
        end)
        local longest: number = 0
        local watching: RBXScriptConnection = runService.Heartbeat:Connect(function(delta: number): ()
            longest = math.max(longest, delta)
        end)
        local started: number = os.clock()
        local at: number = 1
        while at <= #made.segments do
            local last: number = math.min(at + together - 1, #made.segments)
            local finished: number = 0
            for index = at, last do
                task.spawn(function(): ()
                    serializationService:SerializeInstancesAsync(made.segments[index])
                    finished += 1
                end)
            end
            while finished < last - at + 1 do
                runService.Heartbeat:Wait()
            end
            at = last + 1
        end
        local took: number = os.clock() - started
        counting:Disconnect()
        watching:Disconnect()
        note(
            string.format(
                "%d segments of %d, %d calls started together: %s over %d frames, longest frame %s",
                #made.segments,
                STORED_SIZE,
                together,
                ms(took),
                frames,
                ms(longest)
            )
        )
    end
    for _, copy in made.copies do
        copy:Destroy()
    end
end

local function flatChecks(descendants: { Instance }, note: (line: string) -> ()): ()
    local sample: number = math.min(FLAT_SAMPLE, #descendants)
    local copies: { Instance } = {}
    local _, copying: number = timed(function(): boolean
        for at = 1, sample do
            local instance: Instance = descendants[at]
            local copy: Instance = Instance.fromExisting(instance)
            for name, value in instance:GetAttributes() do
                copy:SetAttribute(name, value)
            end
            for _, tag in instance:GetTags() do
                copy:AddTag(tag)
            end
            copies[at] = copy
        end
        return true
    end)
    local _, serializing: number = timed(function(): boolean
        for from = 1, sample, FLAT_BATCH do
            serializationService:SerializeInstancesAsync(table.move(copies, from, math.min(from + FLAT_BATCH - 1, sample), 1, {}))
        end
        return true
    end)
    for _, copy in copies do
        copy:Destroy()
    end
    local scale: number = #descendants / sample
    note(
        string.format(
            "childless copies of %d instances: copying %s, serializing in batches of %d %s; for all %d that is about %s and %s",
            sample,
            ms(copying),
            FLAT_BATCH,
            ms(serializing),
            #descendants,
            ms(copying * scale),
            ms(serializing * scale)
        )
    )
end

return function(arguments: { string }, note: (line: string) -> ()): ()
    local name: string = arguments[1] or "units"
    local bytes: buffer, fetching: number = timed(function(): buffer
        return server.get(`/stored?{name}`)
    end)
    note(string.format("fetched %s: %.1f MB in %s", name, buffer.len(bytes) / 1e6, ms(fetching)))

    local roots: { Instance }, reading: number = timed(function(): { Instance }
        return serializationService:DeserializeInstancesAsync(bytes)
    end)
    local root: Instance = roots[1]
    note(`deserialized in {ms(reading)}`)

    local descendants: { Instance }, listing: number = timed(function(): { Instance }
        return root:GetDescendants()
    end)
    note(`GetDescendants: {#descendants} instances in {ms(listing)}`)

    local sizes: { [Instance]: number }, walking: number = timed(function(): { [Instance]: number }
        return sizesOf(root)
    end)
    note(`walking with GetChildren and sizing every subtree: {ms(walking)}`)

    local _, joints: number = timed(function(): boolean
        for _, instance in descendants do
            local _ = instance:IsA("JointInstance") or instance:IsA("Constraint")
        end
        return true
    end)
    note(`asking every instance whether it is a joint: {ms(joints)}`)

    local _, binding: number = timed(function(): boolean
        local ids: { [Instance]: number } = {}
        local instances: { [number]: Instance } = {}
        for at, instance in descendants do
            ids[instance] = at
            instances[at] = instance
        end
        return true
    end)
    note(`binding every instance to an id in two tables: {ms(binding)}`)

    local whole: buffer, serializing: number = timed(function(): buffer
        return serializationService:SerializeInstancesAsync({ root })
    end)
    note(string.format("serializing the root in one call: %.1f MB in %s", buffer.len(whole) / 1e6, ms(serializing)))

    if arguments[2] == "together" then
        togetherChecks(root, sizes, note)
    else
        segmentChecks(root, sizes, note)
        flatChecks(descendants, note)
    end

    root:Destroy()
end
