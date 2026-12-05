local httpService = game:GetService("HttpService")
local runService = game:GetService("RunService")

local URL: string = "ws://127.0.0.1:34890/socket"
local SECONDS_TO_WAIT: number = 20
local MEGABYTE: number = 1024 * 1024
local SIZES_IN_MEGABYTES: { number } = { 1, 4, 16, 64 }

local function everyByte(): string
    local bytes: { string } = {}
    for value = 0, 255 do
        table.insert(bytes, string.char(value))
    end

    return table.concat(bytes)
end

local function waitFor(done: () -> boolean): boolean
    local started: number = os.clock()
    while not done() do
        if os.clock() - started > SECONDS_TO_WAIT then
            return false
        end
        runService.Heartbeat:Wait()
    end

    return true
end

local function roundTrip(label: string, payload: string, note: (line: string) -> ()): boolean
    local client: any = httpService:CreateWebStreamClient(Enum.WebStreamClientType.WebSocket, { Url = URL })
    local opened: boolean = false
    local closed: boolean = false
    local problem: string? = nil
    local received: string? = nil

    client.Opened:Connect(function(): ()
        opened = true
    end)
    client.Closed:Connect(function(): ()
        closed = true
    end)
    client.Error:Connect(function(code: number, message: string): ()
        problem = `{code} {message}`
    end)
    client.MessageReceived:Connect(function(message: string): ()
        received = message
    end)

    local function finished(): boolean
        return closed or problem ~= nil
    end

    waitFor(function(): boolean
        return opened or finished()
    end)
    if not opened then
        note(`{label}: the socket did not open: {problem}`)
        return false
    end

    local started: number = os.clock()
    local sent: boolean, sendProblem: any = pcall(function(): ()
        client:Send(payload)
    end)
    if not sent then
        note(`{label}: Send failed: {sendProblem}`)
        client:Close()
        return false
    end

    waitFor(function(): boolean
        return received ~= nil or finished()
    end)
    local seconds: number = os.clock() - started
    client:Close()

    if not received then
        note(`{label}: nothing came back; closed = {closed}, error = {problem}`)
        return false
    end

    local kind: string = if string.sub(received, 1, 1) == "t" then "text" else "binary"
    local unchanged: boolean = string.sub(received, 2) == payload
    note(
        `{label}: left Studio as a {kind} frame and `
            .. (if unchanged then "came back unchanged" else `came back different, {#received - 1} bytes for {#payload}`)
            .. string.format("; %.1f ms", seconds * 1000)
    )
    return unchanged
end

return function(_arguments: { string }, note: (line: string) -> ()): ()
    roundTrip("plain text", "hello", note)
    roundTrip("a NUL in the middle", "a\0b", note)
    roundTrip("invalid UTF-8", "\xff\xfe\xc0\x80", note)

    local binaryWorks: boolean = roundTrip("every byte value", everyByte(), note)
    local pattern: string = if binaryWorks then everyByte() else "0123456789abcdef"
    for _, megabytes in SIZES_IN_MEGABYTES do
        local payload: string = string.rep(pattern, megabytes * MEGABYTE / #pattern)
        if not roundTrip(`{megabytes} MB of {if binaryWorks then "every byte value" else "plain text"}`, payload, note) then
            break
        end
    end
end
