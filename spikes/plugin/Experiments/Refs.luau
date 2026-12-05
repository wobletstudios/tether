local serializationService = game:GetService("SerializationService")

local server = require("../Server")

local function same(left: buffer, right: buffer): string
    return if buffer.tostring(left) == buffer.tostring(right) then "identical" else "different"
end

return function(_arguments: { string }, note: (line: string) -> ()): ()
    local outside: Part = Instance.new("Part")
    outside.Name = "Outside"
    outside.Parent = workspace

    local model: Model = Instance.new("Model")
    model.Name = "Holder"

    local inside: Part = Instance.new("Part")
    inside.Name = "Inside"
    inside.Parent = model
    model.PrimaryPart = inside

    local pointsOut: ObjectValue = Instance.new("ObjectValue")
    pointsOut.Name = "PointsOut"
    pointsOut.Value = outside
    pointsOut.Parent = model

    local pointsIn: ObjectValue = Instance.new("ObjectValue")
    pointsIn.Name = "PointsIn"
    pointsIn.Value = inside
    pointsIn.Parent = model

    outside:SetAttribute("Rojo_Id", "target-1")
    pointsOut:SetAttribute("Rojo_Target_Value", "target-1")
    inside:SetAttribute("Number", 1.5)
    inside:SetAttribute("Text", "kept")
    inside:SetAttribute("Flag", true)
    inside:SetAttribute("Vector", Vector3.new(1, 2, 3))
    inside:SetAttribute("Color", Color3.new(1, 0.5, 0))

    local bytes: buffer = serializationService:SerializeInstancesAsync({ model })
    local dumped: any = server.dump(bytes)
    local seen: { [string]: any } = {}
    for _, child in dumped.roots[1].children do
        seen[child.name] = child.properties
    end
    note(`in the file, a Ref that leaves the model is "{seen.PointsOut.Value}", one that stays inside is "{seen.PointsIn.Value}"`)
    note(`in the file, PrimaryPart is "{dumped.roots[1].properties.PrimaryPart}"`)
    note(`in the file, the pointer's attributes are {seen.PointsOut.Attributes}`)

    local loaded = serializationService:DeserializeInstancesAsync(bytes)[1] :: Model
    local loadedOut = loaded:FindFirstChild("PointsOut") :: ObjectValue
    local loadedIn = loaded:FindFirstChild("PointsIn") :: ObjectValue
    local loadedInside = loaded:FindFirstChild("Inside") :: Part
    note(`after loading, the Ref that left is {loadedOut.Value}, and the inner one points at the loaded copy: {loadedIn.Value == loadedInside}`)
    note(`after loading, PrimaryPart points at the loaded copy: {loaded.PrimaryPart == loadedInside}`)
    note(
        `after loading, attributes kept: pointer = {loadedOut:GetAttribute("Rojo_Target_Value") == "target-1"}, `
            .. `number = {loadedInside:GetAttribute("Number") == 1.5}, text = {loadedInside:GetAttribute("Text") == "kept"}, `
            .. `flag = {loadedInside:GetAttribute("Flag") == true}, vector = {loadedInside:GetAttribute("Vector") == Vector3.new(1, 2, 3)}, `
            .. `color = {loadedInside:GetAttribute("Color") == Color3.new(1, 0.5, 0)}`
    )

    note(`serialized again, unchanged: {same(bytes, serializationService:SerializeInstancesAsync({ model }))}`)

    inside.Transparency = 0.5
    inside.Transparency = 0
    note(`serialized after a property was changed and changed back: {same(bytes, serializationService:SerializeInstancesAsync({ model }))}`)

    inside.Name = "Renamed"
    inside.Name = "Inside"
    note(`serialized after a rename and a rename back: {same(bytes, serializationService:SerializeInstancesAsync({ model }))}`)

    local reloaded: buffer = serializationService:SerializeInstancesAsync({ loaded })
    note(`the loaded copy serialized: {same(bytes, reloaded)}, {buffer.len(bytes)} bytes against {buffer.len(reloaded)}`)

    outside:Destroy()
    model:Destroy()
    loaded:Destroy()
end
