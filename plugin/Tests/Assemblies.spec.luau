--!strict
local litmus = require("../../submodules/litmus/lib")
local assemblies = require("../Assemblies")

local expect = litmus.expect
local test = litmus.test

local function part(name: string): BasePart
    local made: Part = Instance.new("Part")
    made.Name = name
    return made
end

local function joined(groups: { { BasePart } }): (part: BasePart) -> { BasePart }
    return function(asked: BasePart): { BasePart }
        for _, group in groups do
            if table.find(group, asked) then
                local others: { BasePart } = {}
                for _, member in group do
                    if member ~= asked then
                        table.insert(others, member)
                    end
                end
                return others
            end
        end
        return {}
    end
end

test("a moved part marks every part jointed to it", function(): ()
    local root, arm, leg = part("Root"), part("Arm"), part("Leg")
    local into: { [Instance]: boolean } = {}

    assemblies.spread({ [root] = true }, joined({ { root, arm, leg } }), into)

    expect.truthy(into[root] and into[arm] and into[leg])
end)

test("an assembly is walked once however many of its parts moved", function(): ()
    local root, arm, leg = part("Root"), part("Arm"), part("Leg")
    local connected = joined({ { root, arm, leg } })
    local asked: number = 0

    assemblies.spread({ [root] = true, [arm] = true, [leg] = true }, function(of: BasePart): { BasePart }
        asked += 1
        return connected(of)
    end, {})

    expect.truthy(asked == 1)
end)

test("a moved part marks nothing outside its own assembly", function(): ()
    local root, arm = part("Root"), part("Arm")
    local loose, other = part("Loose"), part("Other")
    local into: { [Instance]: boolean } = {}

    assemblies.spread({ [root] = true, [loose] = true }, joined({ { root, arm }, { other } }), into)

    expect.truthy(into[root] and into[arm] and into[loose])
    expect.truthy(into[other] == nil)
end)

test("only a part's placement counts as a move", function(): ()
    local brick: BasePart = part("Brick")
    expect.truthy(assemblies.isMove(brick, "CFrame") and assemblies.isMove(brick, "Position"))
    expect.truthy(not assemblies.isMove(brick, "Name") and not assemblies.isMove(brick, "Size"))
    expect.truthy(not assemblies.isMove(Instance.new("Attachment"), "CFrame"))
end)
