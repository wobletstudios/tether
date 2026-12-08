--!strict
local litmus = require("../../submodules/litmus/lib")
local explained = require("../Expect")

local expect = litmus.expect
local test = litmus.test

test("a write explains one change with the value written", function(): ()
    local instance = {}
    explained.wrote(instance, "Name", "Brick")
    expect.truthy(explained.explains(instance, "Name", "Brick"))
    expect.truthy(not explained.explains(instance, "Name", "Brick"))
end)

test("a write does not explain another value or another property", function(): ()
    local instance = {}
    explained.wrote(instance, "Name", "Brick")
    expect.truthy(not explained.explains(instance, "Size", "Brick"))
    expect.truthy(not explained.explains(instance, "Name", "Other"))
    expect.truthy(not explained.explains({}, "Name", "Brick"))
end)

test("a write of nothing explains a change to nothing", function(): ()
    local instance = {}
    explained.wrote(instance, "Parent", nil)
    expect.truthy(explained.explains(instance, "Parent", nil))
end)
