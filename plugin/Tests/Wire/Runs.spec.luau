--!strict
local litmus = require("../../../submodules/litmus/lib")
local runs = require("../../Wire/Runs")

local expect = litmus.expect
local test = litmus.test

test("a run of real ids counts up and a run of orders repeats", function(): ()
    expect.same(runs.expand({ 5, 3 }), { 5, 6, 7 })
    expect.same(runs.expand({ 0, 2, -1, 1, 9, 1 }), { 0, 0, -1, 9 })
    expect.same(runs.expand({}), {})
end)
