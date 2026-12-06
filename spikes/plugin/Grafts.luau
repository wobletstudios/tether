local assetService = game:GetService("AssetService")
local geometryService = game:GetService("GeometryService")
local runService = game:GetService("RunService")
local serializationService = game:GetService("SerializationService")

local server = require("./Server")

export type Case = {
    name: string,
    bytes: () -> buffer,
    problems: (root: any) -> { string },
    seen: ((root: any) -> string)?,
}

local OLD_FORMS: string = "MeshPart=2&Decal=2&Part=2&old"

local function shown(value: any): string
    if typeof(value) == "Instance" then
        return value:GetFullName()
    end
    return tostring(value)
end

local function expect(problems: { string }, what: string, got: any, wanted: any): ()
    if got ~= wanted then
        table.insert(problems, `{what} is {shown(got)}, not {shown(wanted)}`)
    end
end

local function saved(root: Instance): buffer
    return serializationService:SerializeInstancesAsync({ root })
end

local function savedInThePlace(root: Instance): buffer
    root.Parent = workspace
    runService.Heartbeat:Wait()
    local bytes: buffer = saved(root)
    root:Destroy()
    return bytes
end

local function named(class: string, name: string, parent: Instance?): any
    local made: Instance = Instance.new(class)
    made.Name = name
    made.Parent = parent
    return made
end

local function part(name: string, parent: Instance?): Part
    local made: Part = named("Part", name, nil)
    made.Anchored = true
    made.Parent = parent
    return made
end

local function pointer(name: string, target: Instance?, parent: Instance): ObjectValue
    local made: ObjectValue = named("ObjectValue", name, nil)
    made.Value = target
    made.Parent = parent
    return made
end

local function linked(name: string, repointed: boolean): Case
    return {
        name = name,
        bytes = function(): buffer
            local model: Model = named("Model", name)
            local a: Part = part("A", model)
            local b: Part = part("B", model)
            b.Position = Vector3.new(0, 4, 0)
            local c: Part = part("C", named("Folder", "Deeper", named("Folder", "Deep", model)))

            local weld: WeldConstraint = named("WeldConstraint", "Weld", model)
            weld.Part0 = a
            weld.Part1 = if repointed then c else b
            model.PrimaryPart = if repointed then b else a
            pointer("ToDeep", if repointed then b else c, model)
            pointer("ToRoot", model, model)
            pointer("ToNothing", nil, model)
            local own: ObjectValue = pointer("ToItself", nil, model)
            own.Value = own

            return savedInThePlace(model)
        end,
        problems = function(root: any): { string }
            local problems: { string } = {}
            local c: Instance = root.Deep.Deeper.C
            expect(problems, "PrimaryPart", root.PrimaryPart, if repointed then root.B else root.A)
            expect(problems, "Weld.Part0", root.Weld.Part0, root.A)
            expect(problems, "Weld.Part1", root.Weld.Part1, if repointed then c else root.B)
            expect(problems, "ToDeep.Value", root.ToDeep.Value, if repointed then root.B else c)
            expect(problems, "ToRoot.Value", root.ToRoot.Value, root)
            expect(problems, "ToNothing.Value", root.ToNothing.Value, nil)
            expect(problems, "ToItself.Value", root.ToItself.Value, root.ToItself)
            return problems
        end,
    }
end

local CASES: { Case } = {
    linked("refs", false),
    linked("repointed", true),
    {
        name = "outward",
        bytes = function(): buffer
            local model: Model = named("Model", "outward")
            pointer("In", part("A", model), model)
            pointer("Out", part("Outside", nil), model)
            return savedInThePlace(model)
        end,
        problems = function(root: any): { string }
            local problems: { string } = {}
            expect(problems, "In.Value", root.In.Value, root.A)
            expect(problems, "Out.Value", root.Out.Value, nil)
            return problems
        end,
    },
    {
        name = "tags",
        bytes = function(): buffer
            local folder: Folder = named("Folder", "tags")
            folder:AddTag("Gamma")
            folder:SetAttribute("Text", "hello")
            folder:SetAttribute("Number", 1.5)
            folder:SetAttribute("Vector", Vector3.new(1, 2, 3))
            folder:SetAttribute("Flag", true)
            local first: Part = part("First", folder)
            first:AddTag("Alpha")
            first:AddTag("Beta")
            part("Second", folder):AddTag("Alpha")
            return savedInThePlace(folder)
        end,
        problems = function(root: any): { string }
            local problems: { string } = {}
            expect(problems, "the root's tags", table.concat(root:GetTags(), ","), "Gamma")
            expect(problems, "First's tags", #root.First:GetTags(), 2)
            expect(problems, "Second's tags", table.concat(root.Second:GetTags(), ","), "Alpha")
            expect(problems, "Text", root:GetAttribute("Text"), "hello")
            expect(problems, "Number", root:GetAttribute("Number"), 1.5)
            expect(problems, "Vector", root:GetAttribute("Vector"), Vector3.new(1, 2, 3))
            expect(problems, "Flag", root:GetAttribute("Flag"), true)
            return problems
        end,
    },
    {
        name = "nested",
        bytes = function(): buffer
            local folder: Folder = named("Folder", "nested")
            named("Folder", "nested", named("Folder", "nested", folder))
            return savedInThePlace(folder)
        end,
        problems = function(root: any): { string }
            local problems: { string } = {}
            expect(problems, "the name two levels down", root.nested.nested.Name, "nested")
            return problems
        end,
    },
    {
        name = "pointerAcross",
        bytes = function(): buffer
            local model: Model = named("Model", "pointerAcross")
            pointer("Link", nil, model):SetAttribute("Rojo_Target_Value", "harness-across")
            return savedInThePlace(model)
        end,
        problems = function(root: any): { string }
            local problems: { string } = {}
            local beside: any = root.Parent and root.Parent:FindFirstChild("targetAcross")
            expect(problems, "Link.Value", root.Link.Value, if beside then beside.Aim else nil)
            return problems
        end,
        seen = function(root: any): string
            return `Link points at {shown(root.Link.Value)}`
        end,
    },
    {
        name = "targetAcross",
        bytes = function(): buffer
            local model: Model = named("Model", "targetAcross")
            part("Aim", model):SetAttribute("Rojo_Id", "harness-across")
            return savedInThePlace(model)
        end,
        problems = function(_root: any): { string }
            return {}
        end,
    },
    {
        name = "union",
        bytes = function(): buffer
            local model: Model = named("Model", "union")
            local first: Part = part("First", workspace)
            local second: Part = part("Second", workspace)
            second.Position = Vector3.new(1, 1, 0)
            local unions: { any } = geometryService:UnionAsync(first, { second })
            first:Destroy()
            second:Destroy()
            unions[1].Name = "Joined"
            unions[1].Parent = model
            model:SetAttribute("Triangles", unions[1].TriangleCount)
            return savedInThePlace(model)
        end,
        problems = function(root: any): { string }
            local problems: { string } = {}
            expect(problems, "Joined's class", root.Joined.ClassName, "UnionOperation")
            return problems
        end,
        seen = function(root: any): string
            return `{root.Joined.TriangleCount} triangles, {root:GetAttribute("Triangles")} when it was made`
        end,
    },
    {
        name = "editable",
        bytes = function(): buffer
            local folder: Folder = named("Folder", "editable")
            local label: ImageLabel = named("ImageLabel", "Label", folder)
            local image: EditableImage = assetService:CreateEditableImage({ Size = Vector2.new(4, 4) })
            label.ImageContent = Content.fromObject(image)
            folder:SetAttribute("Source", label.ImageContent.SourceType.Name)
            return savedInThePlace(folder)
        end,
        problems = function(_root: any): { string }
            return {}
        end,
        seen = function(root: any): string
            return `ImageContent holds {root.Label.ImageContent.SourceType.Name}, {root:GetAttribute("Source")} when it was made`
        end,
    },
    {
        name = "old",
        bytes = function(): buffer
            return server.get(`/generate.rbxm?{OLD_FORMS}`)
        end,
        problems = function(root: any): { string }
            local problems: { string } = {}
            if root.MeshPart1.MeshId == "" then
                table.insert(problems, "MeshPart1 has no MeshId")
            end
            if root.Decal1.Texture == "" then
                table.insert(problems, "Decal1 has no Texture")
            end
            expect(problems, "Part1's BrickColor", root.Part1.BrickColor.Name, "Bright red")
            return problems
        end,
        seen = function(root: any): string
            return `MeshId "{root.MeshPart1.MeshId}", Texture "{root.Decal1.Texture}"`
        end,
    },
    {
        name = "Terrain",
        bytes = function(): buffer
            workspace.Terrain:FillBlock(CFrame.new(0, -40, 0), Vector3.new(32, 16, 32), Enum.Material.Grass)
            return saved(workspace.Terrain)
        end,
        problems = function(root: any): { string }
            local problems: { string } = {}
            expect(problems, "its class", root.ClassName, "Terrain")
            return problems
        end,
        seen = function(root: any): string
            return `{root:CountCells()} cells are filled`
        end,
    },
}

local grafts = {}

grafts.CASES = CASES

function grafts.case(name: string): Case?
    for _, case in CASES do
        if case.name == name then
            return case
        end
    end
    return nil
end

function grafts.compare(name: string, stored: buffer, spliced: Instance): string
    local alone: { Instance } = serializationService:DeserializeInstancesAsync(stored)
    local beside: boolean = pcall(function(): ()
        alone[1].Name = name
        alone[1].Parent = spliced.Parent
        runService.Heartbeat:Wait()
    end)
    local expected: buffer = saved(alone[1])
    local got: buffer = saved(spliced)
    pcall(function(): ()
        alone[1]:Destroy()
    end)

    local loadedHow: string = if beside then "loaded by the plugin beside it" else "loaded by the plugin and left unparented"
    if buffer.tostring(got) ~= buffer.tostring(expected) then
        server.post(`/store?{name}Expected`, expected)
        server.post(`/store?{name}Got`, got)
        return `DIFFERS: saves as {buffer.len(got)} bytes, and the file {loadedHow} saves as {buffer.len(expected)} (both kept in out/edit)`
    end
    if buffer.tostring(expected) == buffer.tostring(stored) then
        return `saves as the file's own {buffer.len(stored)} bytes`
    end
    return `saves as the same {buffer.len(got)} bytes as the file {loadedHow}, which are not the file's own bytes`
end

function grafts.remarks(case: Case?, root: Instance): string
    if not case then
        return ""
    end

    local remarks: { string } = {}
    local checked: boolean, problems: any = pcall(case.problems, root)
    if not checked then
        table.insert(remarks, `PROBLEM: {problems}`)
    else
        for _, problem in problems do
            table.insert(remarks, `PROBLEM: {problem}`)
        end
    end
    if case.seen then
        local looked: boolean, seen: any = pcall(case.seen, root)
        table.insert(remarks, if looked then seen else `could not look: {seen}`)
    end

    if #remarks == 0 then
        return ""
    end
    return `; {table.concat(remarks, "; ")}`
end

return grafts
