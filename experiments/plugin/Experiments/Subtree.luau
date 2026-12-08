local httpService = game:GetService("HttpService")
local runService = game:GetService("RunService")
local serializationService = game:GetService("SerializationService")
local workspace = game:GetService("Workspace")

local server = require("../Server")

local URL: string = "ws://127.0.0.1:34890/drop"
local HOLDER: string = "SubtreeDrop"
local SECONDS_TO_SETTLE: number = 6
local SECONDS_IDLE: number = 1.5
local NODES_BETWEEN_LOOKS: number = 128

type Frames = { deltas: { number }, connection: RBXScriptConnection }

local function watch(): Frames
    local deltas: { number } = {}
    local last: number = os.clock()
    local connection: RBXScriptConnection = runService.Heartbeat:Connect(function(): ()
        local now: number = os.clock()
        table.insert(deltas, now - last)
        last = now
    end)

    return { deltas = deltas, connection = connection }
end

local function described(frames: Frames): string
    frames.connection:Disconnect()
    local deltas: { number } = frames.deltas
    if #deltas == 0 then
        return "no frames"
    end
    table.sort(deltas)
    local total: number, slow: number = 0, 0
    for _, delta in deltas do
        total += delta
        if delta > 1 / 30 then
            slow += 1
        end
    end

    return string.format(
        "%d frames, %.0f a second, median %.1f ms, 95th %.1f ms, longest %.1f ms, %d over 33 ms",
        #deltas,
        #deltas / total,
        deltas[math.ceil(#deltas / 2)] * 1000,
        deltas[math.ceil(#deltas * 0.95)] * 1000,
        deltas[#deltas] * 1000,
        slow
    )
end

local function held(name: string, note: (line: string) -> ()): Instance
    local holder: Instance? = workspace:FindFirstChild(HOLDER)
    if holder then
        return holder
    end
    local made: Folder = Instance.new("Folder")
    made.Name = HOLDER
    for _, root in serializationService:DeserializeInstancesAsync(server.get(`/stored?{name}`)) do
        root.Parent = made
    end
    local started: number = os.clock()
    made.Parent = workspace
    note(string.format("parented %s into Workspace in %.0f ms", name, (os.clock() - started) * 1000))
    task.wait(SECONDS_TO_SETTLE)

    return made
end

return function(arguments: { string }, note: (line: string) -> ()): ()
    local budget: number = (tonumber(arguments[2]) or 4) / 1000
    local most: number = tonumber(arguments[3]) or 8000
    local callsAFrame: number? = tonumber(arguments[4])
    local root: Instance = held(arguments[1] or "units", note)

    local idle: Frames = watch()
    task.wait(SECONDS_IDLE)
    note(`idle: {described(idle)}`)

    local client: any = httpService:CreateWebStreamClient(Enum.WebStreamClientType.WebSocket, { Url = URL })
    local opened: boolean = false
    local answer: string? = nil
    client.Opened:Connect(function(): ()
        opened = true
    end)
    client.MessageReceived:Connect(function(message: string): ()
        answer = message
    end)
    while not opened do
        runService.Heartbeat:Wait()
    end

    local frames: Frames = watch()
    local started: number = os.clock()
    local frameStarted: number = started
    local function breathe(): ()
        if os.clock() - frameStarted > budget then
            runService.Heartbeat:Wait()
            frameStarted = os.clock()
        end
    end

    local sizes: { [Instance]: number } = {}
    local places: { [Instance]: number } = {}
    local instances: { Instance } = {}
    local count: number = 0
    local function visit(instance: Instance): number
        count += 1
        places[instance] = count
        instances[count] = instance
        if count % NODES_BETWEEN_LOOKS == 0 then
            breathe()
        end
        local size: number = 1
        for _, child in instance:GetChildren() do
            size += visit(child)
        end
        sizes[instance] = size

        return size
    end
    local native: boolean = arguments[5] == "native"
    if not native then
        visit(root)
    end
    local walked: number = os.clock()

    local segments: { { Instance } } = {}
    local copies: { Instance } = {}
    local holding: number = most
    local function place(serialized: Instance, size: number): ()
        if holding + size > most then
            table.insert(segments, {})
            holding = 0
        end
        holding += size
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
        breathe()
    end
    local function number(instance: Instance): ()
        count += 1
        places[instance] = count
        instances[count] = instance
        if count % NODES_BETWEEN_LOOKS == 0 then
            breathe()
        end
    end
    local function splitListed(instance: Instance): ()
        local listed: { Instance } = instance:GetDescendants()
        number(instance)
        if #listed + 1 <= most then
            place(instance, #listed + 1)
            for _, descendant in listed do
                number(descendant)
            end
            return
        end
        local copy: Instance = Instance.fromExisting(instance)
        table.insert(copies, copy)
        place(copy, 1)
        for _, child in instance:GetChildren() do
            splitListed(child)
        end
    end
    if native then
        splitListed(root)
    else
        split(root)
    end
    local cut: number = os.clock()

    local pending: number = 0
    local calling: number, sending: number, bytes: number = 0, 0, 0
    local startedThisFrame: number = 0
    for _, segment in segments do
        if callsAFrame then
            if startedThisFrame >= callsAFrame then
                runService.Heartbeat:Wait()
                startedThisFrame = 0
            end
            startedThisFrame += 1
        else
            breathe()
        end
        pending += 1
        local before: number = os.clock()
        task.spawn(function(): ()
            local payload: buffer = serializationService:SerializeInstancesAsync(segment)
            local resumed: number = os.clock()
            client:Send(buffer.tostring(payload))
            sending += os.clock() - resumed
            bytes += buffer.len(payload)
            pending -= 1
        end)
        calling += os.clock() - before
    end
    while pending > 0 do
        runService.Heartbeat:Wait()
    end
    local sent: number = os.clock()
    local during: string = described(frames)

    client:Send("done")
    while not answer do
        runService.Heartbeat:Wait()
    end
    local answered: number = os.clock()
    client:Close()
    for _, copy in copies do
        copy:Destroy()
    end

    local function ms(seconds: number): string
        return string.format("%.0f ms", seconds * 1000)
    end
    note(
        if callsAFrame
            then `{callsAFrame} serialize calls a frame, {budget * 1000} ms of other work a frame, segments of {most}`
            else `{budget * 1000} ms of work a frame, segments of {most}`
    )
    note(`walked and numbered {count} instances in {ms(walked - started)}; cut into {#segments} segments in {ms(cut - walked)} ({#copies} sent alone)`)
    note(
        string.format(
            "serialized and sent %.1f MB in %s (the calls themselves ran for %s, sending for %s)",
            bytes / 1e6,
            ms(sent - cut),
            ms(calling),
            ms(sending)
        )
    )
    note(`Studio's part: {ms(sent - started)}; answer from the tether side {ms(answered - sent)} later; in all {ms(answered - started)}`)
    note(`frames meanwhile: {during}`)
    note(answer :: string)
end
