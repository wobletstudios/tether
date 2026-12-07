local serializationService = game:GetService("SerializationService")

local measure = require("../Measure")
local server = require("../Server")

local DEFAULT_CALLS: number = 200

local function together(calls: number, call: () -> ()): ()
    local pending: number = calls
    local waiting: thread = coroutine.running()

    for _ = 1, calls do
        task.spawn(function(): ()
            call()
            pending -= 1
            if pending == 0 and coroutine.status(waiting) == "suspended" then
                task.spawn(waiting)
            end
        end)
    end

    if pending > 0 then
        coroutine.yield()
    end
end

local function perCall<T>(measured: measure.Measured<T>, calls: number): string
    return string.format("%.1f ms in all, %.3f ms a call, longest frame %.1f ms", measured.seconds * 1000, measured.seconds * 1000 / calls, measured.longestFrame * 1000)
end

return function(arguments: { string }, note: (line: string) -> ()): ()
    local calls: number = tonumber(arguments[1]) or DEFAULT_CALLS
    local bytes: buffer = server.get("/generate.rbxm?roots&Part=1")
    local part: Instance = serializationService:DeserializeInstancesAsync(bytes)[1]

    local function deserialize(): ()
        serializationService:DeserializeInstancesAsync(bytes)[1]:Destroy()
    end
    local function serialize(): ()
        serializationService:SerializeInstancesAsync({ part })
    end

    note(`{calls} deserialize calls of one part, one after another: {perCall(
        measure.run(function(): nil
            for _ = 1, calls do
                deserialize()
            end
            return nil
        end),
        calls
    )}`)
    note(`{calls} deserialize calls started together: {perCall(
        measure.run(function(): nil
            together(calls, deserialize)
            return nil
        end),
        calls
    )}`)
    note(`{calls} serialize calls of one part, one after another: {perCall(
        measure.run(function(): nil
            for _ = 1, calls do
                serialize()
            end
            return nil
        end),
        calls
    )}`)
    note(`{calls} serialize calls started together: {perCall(
        measure.run(function(): nil
            together(calls, serialize)
            return nil
        end),
        calls
    )}`)

    part:Destroy()
end
