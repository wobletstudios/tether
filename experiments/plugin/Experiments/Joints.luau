local serializationService = game:GetService("SerializationService")
local workspace = game:GetService("Workspace")

local server = require("../Server")

local REFERENCES: { string } = { "Part0", "Part1", "Attachment0", "Attachment1", "Value", "PrimaryPart" }

local function listed(node: any, into: { string }): ()
    local held: { string } = {}
    for _, property in REFERENCES do
        local value: any = node.properties[property]
        if value ~= nil then
            table.insert(held, `{property}={value}`)
        end
    end
    table.insert(into, `{node.name}({table.concat(held, " ")})`)
    for _, child in node.children do
        listed(child, into)
    end
end

local function contents(roots: { Instance }): string
    local dumped: any = server.dump(serializationService:SerializeInstancesAsync(roots))
    local into: { string } = {}
    for _, root in dumped.roots do
        listed(root, into)
    end

    return table.concat(into, ", ")
end

local function joint(class: string, name: string, parent: Instance, from: Instance, to: Instance): Instance
    local made: any = Instance.new(class)
    made.Name = name
    if made:IsA("Constraint") then
        made.Attachment0 = from
        made.Attachment1 = to
    else
        made.Part0 = from
        made.Part1 = to
    end
    made.Parent = parent

    return made
end

return function(_arguments: { string }, note: (line: string) -> ()): ()
    local outside: Part = Instance.new("Part")
    outside.Name = "Outside"
    outside.Anchored = true
    local outsideAttachment: Attachment = Instance.new("Attachment")
    outsideAttachment.Name = "OutsideAttachment"
    outsideAttachment.Parent = outside
    outside.Parent = workspace

    local model: Model = Instance.new("Model")
    model.Name = "Pasted"
    local inside: Part = Instance.new("Part")
    inside.Name = "Inside"
    inside.Anchored = true
    inside.Parent = model
    local insideAttachment: Attachment = Instance.new("Attachment")
    insideAttachment.Name = "InsideAttachment"
    insideAttachment.Parent = inside
    local other: Part = Instance.new("Part")
    other.Name = "Other"
    other.Parent = model

    local weld = joint("Weld", "WeldOut", model, inside, outside) :: Weld
    local under: StringValue = Instance.new("StringValue")
    under.Name = "UnderWeldOut"
    under.Parent = weld
    joint("Motor6D", "MotorOut", model, inside, outside)
    joint("WeldConstraint", "WeldConstraintOut", model, inside, outside)
    joint("RigidConstraint", "RigidOut", model, insideAttachment, outsideAttachment)
    joint("RopeConstraint", "RopeOut", model, insideAttachment, outsideAttachment)
    joint("Weld", "WeldIn", model, inside, other)
    local pointer: ObjectValue = Instance.new("ObjectValue")
    pointer.Name = "PointerOut"
    pointer.Value = outside
    pointer.Parent = model
    model.Parent = workspace

    note(`1. the subtree alone: {contents({ model })}`)
    note(`2. the subtree with the outside part in the same call: {contents({ model, outside })}`)

    local copy = Instance.fromExisting(weld) :: Weld
    note(`3. a copy of WeldOut keeps Part0: {copy.Part0 == inside}, Part1: {copy.Part1 == outside}`)
    note(`4. that copy alone: {contents({ copy })}`)
    note(`5. that copy with the subtree: {contents({ model, copy })}`)
    copy.Part1 = nil
    note(`6. the copy with Part1 cleared, with the subtree: {contents({ model, copy })}`)
    note(`7. the copy with Part1 cleared, alone: {contents({ copy })}`)
    copy.Part0 = nil
    note(`8. the copy with both cleared, alone: {contents({ copy })}`)
    note(`9. the real weld is untouched: Part0 {weld.Part0 == inside}, Part1 {weld.Part1 == outside}`)

    local rigid = model:FindFirstChild("RigidOut") :: RigidConstraint
    local rigidCopy = Instance.fromExisting(rigid) :: RigidConstraint
    rigidCopy.Attachment1 = nil
    note(`10. a copy of RigidOut with the outside attachment cleared, with the subtree: {contents({ model, rigidCopy })}`)
    rigidCopy.Attachment0 = nil
    note(`11. that copy with both cleared, alone: {contents({ rigidCopy })}`)

    copy:Destroy()
    rigidCopy:Destroy()
    model:Destroy()
    outside:Destroy()
end
