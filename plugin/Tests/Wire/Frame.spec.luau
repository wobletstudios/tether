--!strict
local litmus = require("../../../submodules/litmus/lib")
local frame = require("../../Wire/Frame")

local expect = litmus.expect
local test = litmus.test

test("a frame is its header length, its header, then its payload", function(): ()
    local encoded: string = frame.encode('{"type":"tree"}', buffer.fromstring("\0\1\2payload"))
    expect.truthy(string.unpack("<I4", encoded) == 15)
    expect.truthy(string.sub(encoded, 5, 19) == '{"type":"tree"}')

    local decoded = frame.decode(encoded)
    expect.truthy(decoded.header == '{"type":"tree"}')
    expect.truthy(decoded.payload ~= nil and buffer.tostring(decoded.payload) == "\0\1\2payload")
end)

test("a frame without a payload decodes without one", function(): ()
    local decoded = frame.decode(frame.encode("{}", nil))
    expect.truthy(decoded.header == "{}")
    expect.truthy(decoded.payload == nil)
end)

test("a frame cut short is refused", function(): ()
    expect.truthy(not pcall(frame.decode, "\1\0"))
    expect.truthy(not pcall(frame.decode, string.pack("<I4", 10) .. "{}"))
end)
