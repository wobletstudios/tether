--!strict
type Running = {
    started: number,
    stepStarted: number,
    step: string,
    took: { string },
}

export type Finished = {
    seconds: number,
    steps: string,
}

local running: Running? = nil

local joinTimer = {}

function joinTimer.step(step: string): ()
    local now: number = os.clock()
    local current: Running? = running
    if current == nil then
        running = { started = now, stepStarted = now, step = step, took = {} }
        return
    end
    table.insert(current.took, string.format("%s %.1f s", current.step, now - current.stepStarted))
    current.stepStarted = now
    current.step = step
end

function joinTimer.isRunning(): boolean
    return running ~= nil
end

function joinTimer.finish(): Finished?
    local current: Running? = running
    if current == nil then
        return nil
    end
    running = nil
    local now: number = os.clock()
    table.insert(current.took, string.format("%s %.1f s", current.step, now - current.stepStarted))

    return { seconds = now - current.started, steps = table.concat(current.took, ", ") }
end

function joinTimer.cancel(): ()
    running = nil
end

return joinTimer
