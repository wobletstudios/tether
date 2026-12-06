--!strict
local expect = require("../Expect")
local frame = require("../Frame")
local runs = require("../Runs")

local passed: number = 0

local function check(name: string, body: () -> ()): ()
    local ok: boolean, problem: any = pcall(body)
    if not ok then
        error(`{name}: {problem}`, 0)
    end
    passed += 1
end

local function same(left: { number }, right: { number }): ()
    assert(#left == #right, `{#left} values, expected {#right}`)
    for index, value in left do
        assert(value == right[index], `value {index} is {value}, expected {right[index]}`)
    end
end

check("a frame is its header length, its header, then its payload", function(): ()
    local encoded: string = frame.encode('{"type":"tree"}', buffer.fromstring("\0\1\2payload"))
    assert(string.unpack("<I4", encoded) == 15)
    assert(string.sub(encoded, 5, 19) == '{"type":"tree"}')

    local decoded = frame.decode(encoded)
    assert(decoded.header == '{"type":"tree"}')
    assert(decoded.payload ~= nil and buffer.tostring(decoded.payload) == "\0\1\2payload")
end)

check("a frame without a payload decodes without one", function(): ()
    local decoded = frame.decode(frame.encode("{}", nil))
    assert(decoded.header == "{}")
    assert(decoded.payload == nil)
end)

check("a frame cut short is refused", function(): ()
    assert(not pcall(frame.decode, "\1\0"))
    assert(not pcall(frame.decode, string.pack("<I4", 10) .. "{}"))
end)

check("a run of real ids counts up and a run of orders repeats", function(): ()
    same(runs.expand({ 5, 3 }), { 5, 6, 7 })
    same(runs.expand({ 0, 2, -1, 1, 9, 1 }), { 0, 0, -1, 9 })
    same(runs.expand({}), {})
end)

check("a write explains one change with the value written", function(): ()
    local instance = {}
    expect.wrote(instance, "Name", "Brick")
    assert(expect.explains(instance, "Name", "Brick"))
    assert(not expect.explains(instance, "Name", "Brick"))
end)

check("a write does not explain another value or another property", function(): ()
    local instance = {}
    expect.wrote(instance, "Name", "Brick")
    assert(not expect.explains(instance, "Size", "Brick"))
    assert(not expect.explains(instance, "Name", "Other"))
    assert(not expect.explains({}, "Name", "Brick"))
end)

check("a write of nothing explains a change to nothing", function(): ()
    local instance = {}
    expect.wrote(instance, "Parent", nil)
    assert(expect.explains(instance, "Parent", nil))
end)

print(`{passed} checks passed`)
