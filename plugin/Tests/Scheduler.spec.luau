--!strict
local litmus = require("../../submodules/litmus/lib")
local scheduler = require("../Scheduler")

local expect = litmus.expect
local test = litmus.test

test("work within its seconds goes on without yielding", function(): ()
    local finished: boolean = false
    task.spawn(function(): ()
        scheduler.begin(60)
        scheduler.breathe()
        finished = true
    end)

    expect.equal(finished, true)
end)

test("work past its seconds yields, and goes on later", function(): ()
    local finished: boolean = false
    task.spawn(function(): ()
        scheduler.begin(-1)
        scheduler.breathe()
        finished = true
    end)

    expect.equal(finished, false)
    task.wait(0.1)
    expect.equal(finished, true)
end)
