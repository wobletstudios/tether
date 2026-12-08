--!strict
local litmus = require("../../../submodules/litmus/lib")
local tree = require("../Tree")
local walk = require("../../Packet/Walk")

local expect = litmus.expect
local test = litmus.test

local REFS: { [string]: { string } } = { ObjectValue = { "Value" }, Weld = { "Part0", "Part1" } }

type Built = { root: Instance, skipped: Instance }

-- Root { A { A1, Pointer }, Skipped { Below }, B }
local function built(): Built
    local root: Instance = tree.new("Model", "Root", nil)
    local a: Instance = tree.new("Folder", "A", root)
    tree.new("Part", "A1", a)
    tree.new("ObjectValue", "Pointer", a)
    local skipped: Instance = tree.new("Folder", "Skipped", root)
    tree.new("Part", "Below", skipped)
    tree.new("Part", "B", root)

    return { root = root, skipped = skipped }
end

local function taking(leftOut: Instance?, took: { string }): walk.Taking
    return {
        refs = REFS,
        isLeftOut = function(child: Instance, class: string): boolean
            expect.equal(class, child.ClassName)
            return child == leftOut
        end,
        took = function(instance: Instance, at: number): ()
            took[at] = instance.Name
        end,
    }
end

test("a walk lists a parent before what is below it, in the order of its children", function(): ()
    local sent: walk.Sent = walk.nothing()
    local took: { string } = {}
    walk.into(sent, built().root, taking(nil, took))

    expect.same(tree.names(sent.instances), { "Root", "A", "A1", "Pointer", "Skipped", "Below", "B" })
    expect.same(took, { "Root", "A", "A1", "Pointer", "Skipped", "Below", "B" })
    expect.same(sent.parent, { [2] = 1, [3] = 2, [4] = 2, [5] = 1, [6] = 5, [7] = 1 })
    expect.same(sent.size, { 7, 3, 1, 1, 2, 1, 1 })
    expect.same(sent.tops, { 1 })
    expect.same(sent.pointing, { 4 })
    expect.same(sent.apart, {})
end)

test("a child left out is not walked, and marks everything above it apart", function(): ()
    local made: Built = built()
    local inner: Instance = tree.new("Folder", "Inner", made.root:FindFirstChild("A"))
    local hidden: Instance = tree.new("Part", "Hidden", inner)
    tree.new("Part", "UnderHidden", hidden)

    local sent: walk.Sent = walk.nothing()
    walk.into(sent, made.root, taking(hidden, {}))

    expect.same(tree.names(sent.instances), { "Root", "A", "A1", "Pointer", "Inner", "Skipped", "Below", "B" })
    expect.same(sent.size, { 8, 4, 1, 1, 1, 2, 1, 1 })
    expect.same(sent.apart, { [1] = true, [2] = true, [5] = true })
end)

test("a second walk goes on from the first, and each top is kept", function(): ()
    local sent: walk.Sent = walk.nothing()
    local made: Built = built()
    local other: Instance = tree.new("Folder", "Other", nil)
    tree.new("Weld", "Joint", other)

    walk.into(sent, made.skipped, taking(nil, {}))
    walk.into(sent, other, taking(nil, {}))

    expect.same(tree.names(sent.instances), { "Skipped", "Below", "Other", "Joint" })
    expect.same(sent.parent, { [2] = 1, [4] = 3 })
    expect.same(sent.size, { 2, 1, 2, 1 })
    expect.same(sent.tops, { 1, 3 })
    expect.same(sent.pointing, { 4 })
end)

test("instances already listed in walk order read the same as walking them", function(): ()
    local walked: walk.Sent = walk.nothing()
    walk.into(walked, built().root, taking(nil, {}))

    local listed: walk.Listed = walk.listed(walked.instances, REFS)

    expect.same(listed.sent.parent, walked.parent)
    expect.same(listed.sent.size, walked.size)
    expect.same(listed.sent.tops, walked.tops)
    expect.same(listed.sent.pointing, walked.pointing)
    for place, instance in walked.instances do
        expect.equal(listed.at[instance], place)
    end
end)

test("listed instances that are not one subtree each begin a walk of their own", function(): ()
    local made: Built = built()
    local a: Instance = made.root:FindFirstChild("A") :: Instance
    local listed: walk.Listed = walk.listed({ a, a:FindFirstChild("A1") :: Instance, made.skipped }, REFS)

    expect.same(listed.sent.parent, { [2] = 1 })
    expect.same(listed.sent.size, { 2, 1, 1 })
    expect.same(listed.sent.tops, { 1, 3 })
end)

test("the shape of a walk is how many children of each instance were kept", function(): ()
    local made: Built = built()
    local walked: walk.Walked = walk.of(made.root, function(instance: Instance): boolean
        return instance == made.skipped
    end)

    expect.same(tree.names(walked.instances), { "Root", "A", "A1", "Pointer", "B" })
    expect.same(walked.shape, { 2, 2, 0, 0, 0 })
end)
