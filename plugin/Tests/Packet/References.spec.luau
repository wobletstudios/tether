--!strict
local litmus = require("../../../submodules/litmus/lib")
local references = require("../../Packet/References")
local tree = require("../Tree")

local expect = litmus.expect
local test = litmus.test

test("only the reference properties that hold an instance are found", function(): ()
    local part: Instance = tree.new("Part", "Part", nil)
    local weld: Instance = tree.new("Weld", "Weld", nil);
    (weld :: any).Part1 = part

    local found = references.of(weld, { Weld = { "Part0", "Part1" } })

    expect.equal(#found, 1)
    expect.equal(found[1].property, "Part1")
    expect.equal(found[1].target, part)
end)

test("a class without reference properties, or a property it does not have, finds nothing", function(): ()
    local part: Instance = tree.new("Part", "Part", nil)

    expect.same(references.of(part, { Weld = { "Part0" } }), {})
    expect.same(references.of(part, { Part = { "NoSuchProperty" } }), {})
end)
