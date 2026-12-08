local workspace = game:GetService("Workspace")

local SECONDS_FOR_TETHER: number = 3

return function(_arguments: { string }, note: (line: string) -> ()): ()
    local outside: Part = Instance.new("Part")
    outside.Name = "Outside"
    outside.Anchored = true
    outside.Parent = workspace
    task.wait(SECONDS_FOR_TETHER)

    local model: Model = Instance.new("Model")
    model.Name = "Pasted"
    local inside: Part = Instance.new("Part")
    inside.Name = "Inside"
    inside.Anchored = true
    inside.Parent = model
    local weld: Weld = Instance.new("Weld")
    weld.Name = "WeldOut"
    weld.Part0 = inside
    weld.Part1 = outside
    weld.Parent = model
    local under: StringValue = Instance.new("StringValue")
    under.Name = "UnderWeldOut"
    under.Value = "kept"
    under.Parent = weld
    local constraint: WeldConstraint = Instance.new("WeldConstraint")
    constraint.Name = "ConstraintOut"
    constraint.Part0 = inside
    constraint.Part1 = outside
    constraint.Parent = model
    local pointer: ObjectValue = Instance.new("ObjectValue")
    pointer.Name = "PointerOut"
    pointer.Value = outside
    pointer.Parent = model
    local within: Weld = Instance.new("Weld")
    within.Name = "WeldIn"
    within.Part0 = inside
    within.Part1 = inside
    within.Parent = model
    model.Parent = workspace
    note("added Pasted, with joints to Outside")
    task.wait(SECONDS_FOR_TETHER)

    outside.Transparency = 0.5
    inside.Name = "InsideRenamed"
    local moved: Folder = Instance.new("Folder")
    moved.Name = "Holder"
    moved.Parent = workspace
    pointer.Parent = moved
    note("changed a property, renamed, and moved PointerOut into a new Holder")
    task.wait(SECONDS_FOR_TETHER)

    under:Destroy()
    note("removed UnderWeldOut")
    task.wait(SECONDS_FOR_TETHER)
end
