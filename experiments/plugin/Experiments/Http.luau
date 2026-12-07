local httpService = game:GetService("HttpService")

local measure = require("../Measure")

local ECHO: string = "http://127.0.0.1:34890/echo"
local MEGABYTE: number = 1024 * 1024
local SIZES_IN_MEGABYTES: { number } = { 1, 4, 16, 32, 64 }

local FIRST_CLOSED_PORT: number = 34950
local CLOSED_PORTS: number = 16

local REQUESTS_PAST_THE_DOCUMENTED_LIMIT: number = 2200
local IN_FLIGHT: number = 5
local PROGRESS_EVERY: number = 200

local function everyByte(): string
    local bytes: { string } = {}
    for value = 0, 255 do
        table.insert(bytes, string.char(value))
    end

    return table.concat(bytes)
end

local function closed(port: number): string
    local _answered: boolean, problem: any = pcall(function(): any
        return httpService:RequestAsync({ Url = `http://127.0.0.1:{port}/hello`, Method = "GET" })
    end)

    return tostring(problem)
end

local function together(count: number, inFlight: number, call: (index: number) -> ()): ()
    local nextIndex: number = 1
    local running: number = inFlight
    local waiting: thread = coroutine.running()

    for _ = 1, inFlight do
        task.spawn(function(): ()
            while nextIndex <= count do
                local index: number = nextIndex
                nextIndex += 1
                call(index)
            end
            running -= 1
            if running == 0 and coroutine.status(waiting) == "suspended" then
                task.spawn(waiting)
            end
        end)
    end

    if running > 0 then
        coroutine.yield()
    end
end

return function(arguments: { string }, note: (line: string) -> ()): ()
    local pattern: string = everyByte()

    for _, megabytes in SIZES_IN_MEGABYTES do
        local body: string = string.rep(pattern, megabytes * MEGABYTE / #pattern)
        local echoed = measure.run(function(): string
            local answered: boolean, response: any = pcall(function(): any
                return httpService:RequestAsync({
                    Url = ECHO,
                    Method = "POST",
                    Headers = { ["Content-Type"] = "application/octet-stream" },
                    Body = body,
                })
            end)
            if not answered then
                return `failed: {response}`
            end
            if not response.Success then
                return `answered {response.StatusCode}`
            end

            return if response.Body == body then "came back unchanged" else `came back different, {#response.Body} bytes`
        end)
        note(`{megabytes} MB there and back: {echoed.value}; {measure.describe(echoed)}`)
        if echoed.value ~= "came back unchanged" then
            break
        end
    end

    local first: string = ""
    local oneByOne = measure.run(function(): nil
        for offset = 0, CLOSED_PORTS - 1 do
            first = closed(FIRST_CLOSED_PORT + offset)
        end
        return nil
    end)
    note(`{CLOSED_PORTS} closed ports, one request at a time: {measure.describe(oneByOne)}; each fails with: {first}`)

    local fourAtOnce = measure.run(function(): nil
        together(CLOSED_PORTS, 4, function(index: number): ()
            closed(FIRST_CLOSED_PORT + index - 1)
        end)
        return nil
    end)
    note(`{CLOSED_PORTS} closed ports, four in flight: {measure.describe(fourAtOnce)}`)

    if arguments[1] ~= "limit" then
        return
    end

    local firstDifferent: number? = nil
    local different: string = ""
    local progress: { string } = {}
    local started: number = os.clock()
    local flood = measure.run(function(): nil
        together(REQUESTS_PAST_THE_DOCUMENTED_LIMIT, IN_FLIGHT, function(index: number): ()
            local problem: string = closed(FIRST_CLOSED_PORT)
            if problem ~= first and (not firstDifferent or index < firstDifferent) then
                firstDifferent = index
                different = problem
            end
            if index % PROGRESS_EVERY == 0 then
                table.insert(progress, string.format("%d after %.1f s", index, os.clock() - started))
            end
        end)
        return nil
    end)
    note(`{REQUESTS_PAST_THE_DOCUMENTED_LIMIT} requests to a closed port: {measure.describe(flood)}`)
    note(`  progress: {table.concat(progress, ", ")}`)
    note(if firstDifferent then `  request {firstDifferent} failed differently: {different}` else "  every one failed the same way, so refused requests are not limited")
end
