--!strict
local litmus = require("../../../submodules/litmus/lib")
local segments = require("../../Packet/Segments")
local tree = require("../Tree")
local walk = require("../../Packet/Walk")

local expect = litmus.expect
local test = litmus.test

local REFS: { [string]: { string } } = { ObjectValue = { "Value" }, Weld = { "Part0", "Part1" } }
local UNDER: number = 77

type Options = {
    leftOut: Instance?,
    carriers: { segments.Carrier }?,
}

type Packing = {
    packed: segments.Packed,
    sent: walk.Sent,
    place: { [Instance]: number },
}

local function packing(roots: { Instance }, options: Options): Packing
    local place: { [Instance]: number } = {}
    local sent: walk.Sent = walk.nothing()
    for _, root in roots do
        walk.into(sent, root, {
            refs = REFS,
            isLeftOut = function(child: Instance): boolean
                return child == options.leftOut
            end,
            took = function(instance: Instance, at: number): ()
                place[instance] = at
            end,
        })
    end
    local packed: segments.Packed = segments.pack({
        sent = sent,
        placeOf = function(instance: Instance): number?
            return place[instance]
        end,
        carriers = options.carriers or {},
        refs = REFS,
        under = function(): number
            return UNDER
        end,
    })

    return { packed = packed, sent = sent, place = place }
end

local function many(parent: Instance, count: number): ()
    for index = 1, count do
        tree.new("Part", `Part{index}`, parent)
    end
end

local function held(packed: segments.Packed): { number }
    local sizes: { number } = {}
    for index, segment in packed.segments do
        sizes[index] = segment.held
    end

    return sizes
end

test("an address counts down from -1 as positions count up from 0", function(): ()
    expect.equal(segments.address(0), -1)
    expect.equal(segments.address(41), -42)
end)

test("a small subtree goes whole, as one piece under what the caller names", function(): ()
    local model: Instance = tree.new("Model", "Model", nil)
    many(model, 2)

    local packed: segments.Packed = packing({ model }, {}).packed

    expect.equal(packed.count, 3)
    expect.equal(#packed.segments, 1)
    expect.equal(packed.segments[1].serialized[1], model)
    expect.same(packed.segments[1].placed, { { at = 0, under = UNDER } })
    expect.same(held(packed), { 3 })
    expect.same(packed.refs, {})
    expect.same(packed.leaving, {})
end)

test("small subtrees share a segment, each at the position its walk began", function(): ()
    local first: Instance = tree.new("Model", "First", nil)
    many(first, 2)
    local second: Instance = tree.new("Model", "Second", nil)

    local packed: segments.Packed = packing({ first, second }, {}).packed

    expect.same(packed.segments[1].placed, { { at = 0, under = UNDER }, { at = 3, under = UNDER } })
    expect.equal(packed.segments[1].serialized[2], second)
end)

test("a subtree over a segment sends a copy of its top alone and cuts its children", function(): ()
    local root: Instance = tree.new("Folder", "Root", nil)
    for index = 1, 3 do
        many(tree.new("Folder", `Child{index}`, root), 3000)
    end

    local packed: segments.Packed = packing({ root }, {}).packed

    expect.equal(packed.count, 9004)
    expect.same(held(packed), { 6003, 3001 })
    local first = packed.segments[1]
    expect.truthy(first.serialized[1] ~= root)
    expect.equal(first.serialized[1].ClassName, "Folder")
    expect.equal(#first.serialized[1]:GetChildren(), 0)
    expect.equal(first.serialized[2], root:FindFirstChild("Child1"))
    expect.same(first.placed, { { at = 0, under = UNDER }, { at = 1, under = -1 }, { at = 3002, under = -1 } })
    expect.same(packed.segments[2].placed, { { at = 6003, under = -1 } })
end)

test("no segment holds more than the most instances of a call", function(): ()
    local roots: { Instance } = {}
    for index = 1, 5 do
        roots[index] = tree.new("Folder", `Root{index}`, nil)
        many(roots[index], 2999)
    end

    local packed: segments.Packed = packing(roots, {}).packed

    expect.same(held(packed), { 6000, 6000, 3000 })
end)

test("an instance with a child that is not sent goes as a copy, and so does what is above it", function(): ()
    local root: Instance = tree.new("Model", "Root", nil)
    local inner: Instance = tree.new("Folder", "Inner", root)
    local hidden: Instance = tree.new("Part", "Hidden", inner)
    local kept: Instance = tree.new("Folder", "Kept", inner)
    many(kept, 2)
    local beside: Instance = tree.new("Part", "Beside", root)

    local packed: segments.Packed = packing({ root }, { leftOut = hidden }).packed

    expect.equal(packed.count, 6)
    local only = packed.segments[1]
    expect.truthy(only.serialized[1] ~= root and only.serialized[1].ClassName == "Model")
    expect.truthy(only.serialized[2] ~= inner and only.serialized[2].ClassName == "Folder")
    expect.equal(only.serialized[3], kept)
    expect.equal(only.serialized[4], beside)
    expect.same(only.placed, {
        { at = 0, under = UNDER },
        { at = 1, under = -1 },
        { at = 2, under = -2 },
        { at = 5, under = -1 },
    })
end)

test("a joint whose parts are sent whole with it stays in its subtree, its references in the bytes", function(): ()
    local model: Instance = tree.new("Model", "Model", nil)
    local a: Instance = tree.new("Part", "A", model)
    local b: Instance = tree.new("Part", "B", model)
    local weld: any = tree.new("Weld", "Weld", model)
    weld.Part0 = a
    weld.Part1 = b

    local packed: segments.Packed = packing({ model }, {}).packed

    expect.same(packed.segments[1].placed, { { at = 0, under = UNDER } })
    expect.same(held(packed), { 4 })
    expect.same(packed.refs, {})
    expect.same(packed.leaving, {})
end)

test("a joint to an instance that is not sent goes as a copy of its own, its references listed", function(): ()
    local outside: Instance = tree.new("Part", "Outside", nil)
    local model: Instance = tree.new("Model", "Model", nil)
    local inside: Instance = tree.new("Part", "Inside", model)
    local weld: any = tree.new("Weld", "Weld", model)
    weld.Part0 = inside
    weld.Part1 = outside
    local below: Instance = tree.new("StringValue", "Below", weld)
    tree.new("Part", "After", model)

    local packed: segments.Packed = packing({ model }, {}).packed

    expect.equal(packed.count, 5)
    local only = packed.segments[1]
    expect.equal(only.serialized[1], model)
    expect.truthy(only.serialized[2] ~= weld and only.serialized[2].ClassName == "Weld")
    expect.equal(only.serialized[3], below)
    expect.same(only.placed, { { at = 0, under = UNDER }, { at = 2, under = -1 }, { at = 3, under = -3 } })
    expect.same(held(packed), { 5 })
    expect.same(packed.refs, { { from = -3, property = "Part0", to = -2 } })
    expect.equal(#packed.leaving, 1)
    expect.equal(packed.leaving[1].from, 2)
    expect.equal(packed.leaving[1].property, "Part1")
    expect.equal(packed.leaving[1].target, outside)
end)

test("a joint to a part that cannot go whole is sent apart too", function(): ()
    local root: Instance = tree.new("Model", "Root", nil)
    local part: Instance = tree.new("Part", "Part", root)
    local hidden: Instance = tree.new("Decal", "Hidden", part)
    local weld: any = tree.new("Weld", "Weld", root)
    weld.Part0 = part

    local packed: segments.Packed = packing({ root }, { leftOut = hidden }).packed

    local only = packed.segments[1]
    expect.truthy(only.serialized[3] ~= weld and only.serialized[3].ClassName == "Weld")
    expect.same(only.placed, { { at = 0, under = UNDER }, { at = 1, under = -1 }, { at = 2, under = -1 } })
    expect.same(packed.refs, { { from = -3, property = "Part0", to = -2 } })
end)

test("a joint between subtrees keeps them in one segment, however large", function(): ()
    local first: Instance = tree.new("Model", "First", nil)
    many(first, 4999)
    local second: Instance = tree.new("Model", "Second", nil)
    many(second, 4999)

    expect.same(held(packing({ first, second }, {}).packed), { 5000, 5000 })

    local weld: any = tree.new("Weld", "Weld", first)
    weld.Part0 = first:FindFirstChild("Part1")
    weld.Part1 = second:FindFirstChild("Part1")
    local packed: segments.Packed = packing({ first, second }, {}).packed

    expect.same(held(packed), { 10001 })
    expect.same(packed.refs, {})
end)

test("a reference that is no joint stays with its subtree, listed when its target is in another segment", function(): ()
    local first: Instance = tree.new("Model", "First", nil)
    many(first, 4999)
    local second: Instance = tree.new("Model", "Second", nil)
    many(second, 4999)
    local near: any = tree.new("ObjectValue", "Near", second)
    near.Value = second:FindFirstChild("Part1")
    local far: any = tree.new("ObjectValue", "Far", second)
    far.Value = first:FindFirstChild("Part1")
    local nowhere: any = tree.new("ObjectValue", "Nowhere", second)
    nowhere.Value = tree.new("Part", "Unsent", nil)

    local made: Packing = packing({ first, second }, {})

    expect.same(held(made.packed), { 5000, 5003 })
    expect.same(made.packed.refs, {
        { from = segments.address(made.place[far] - 1), property = "Value", to = segments.address(1) },
    })
    expect.equal(#made.packed.leaving, 1)
    expect.equal(made.packed.leaving[1].from, made.place[nowhere] - 1)
end)

test("a carrier takes a position after what is sent, in a segment apart, its references listed", function(): ()
    local model: Instance = tree.new("Model", "Model", nil)
    local part: Instance = tree.new("Part", "Part", model)
    local existing: any = tree.new("ObjectValue", "Existing", nil)
    existing.Value = part
    local standIn: Instance = tree.new("ObjectValue", "StandIn", nil)

    local packed: segments.Packed = packing({ model }, {
        carriers = { { instance = existing, standIn = standIn } },
    }).packed

    expect.equal(packed.count, 3)
    expect.same(held(packed), { 2, 1 })
    expect.equal(packed.segments[2].serialized[1], standIn)
    expect.same(packed.segments[2].placed, { { at = 2, under = 0 } })
    expect.same(packed.refs, { { from = -3, property = "Value", to = -2 } })
end)

test("carriers alone make a delivery with nothing sent", function(): ()
    local existing: Instance = tree.new("Part", "Existing", nil)
    local standIn: Instance = tree.new("Part", "StandIn", nil)

    local packed: segments.Packed = packing({}, {
        carriers = { { instance = existing, standIn = standIn } },
    }).packed

    expect.equal(packed.count, 1)
    expect.same(packed.segments[#packed.segments].placed, { { at = 0, under = 0 } })
end)
