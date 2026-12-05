local runService = game:GetService("RunService")

export type Measured<T> = {
    value: T,
    seconds: number,
    longestFrame: number,
}

local FRAMES_UNTIL_HEARTBEAT_REPORTS_A_STALL: number = 2

local measure = {}

function measure.run<T>(work: () -> T): Measured<T>
    local longestFrame: number = 0
    local watching: RBXScriptConnection = runService.Heartbeat:Connect(function(delta: number): ()
        longestFrame = math.max(longestFrame, delta)
    end)

    local started: number = os.clock()
    local value: T = work()
    local seconds: number = os.clock() - started

    for _ = 1, FRAMES_UNTIL_HEARTBEAT_REPORTS_A_STALL do
        runService.Heartbeat:Wait()
    end
    watching:Disconnect()

    return { value = value, seconds = seconds, longestFrame = longestFrame }
end

function measure.describe<T>(measured: Measured<T>): string
    return string.format("%.1f ms, longest frame %.1f ms", measured.seconds * 1000, measured.longestFrame * 1000)
end

return measure
