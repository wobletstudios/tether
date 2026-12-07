local serializationService = game:GetService("SerializationService")

local measure = require("../Measure")
local server = require("../Server")

local GENERATED_SIZE: Vector3 = Vector3.new(4, 1, 2)

local function arrivedAsWritten(instance: Instance): boolean
    local index: number? = tonumber(string.match(instance.Name, "%d+$"))
    if not index or instance.Name ~= `{instance.ClassName}{index}` then
        return false
    end
    if instance:GetAttribute("Index") ~= index or not instance:HasTag("Generated") then
        return false
    end

    if instance:IsA("LuaSourceContainer") then
        return (instance :: any).Source == `return {index}\n`
    end
    if instance:IsA("BasePart") then
        return instance.Anchored
            and instance.Size == GENERATED_SIZE
            and instance.Position == Vector3.new(index * 4, 0.5, 0)
    end

    return true
end

local function arrival(generated: Instance): { string }
    local classes: { string } = {}
    local seen: { [string]: number } = {}
    local asWritten: { [string]: number } = {}
    local orderKept: boolean = true

    for _, child in generated:GetChildren() do
        local class: string = child.ClassName
        if not seen[class] then
            table.insert(classes, class)
            seen[class] = 0
            asWritten[class] = 0
        end

        seen[class] += 1
        if child.Name ~= `{class}{seen[class]}` then
            orderKept = false
        end
        if arrivedAsWritten(child) then
            asWritten[class] += 1
        end
    end

    local lines: { string } = {}
    for _, class in classes do
        table.insert(lines, `{class}: {asWritten[class]} of {seen[class]} arrived as written`)
    end
    table.insert(lines, `child order kept: {if orderKept then "yes" else "no"}`)

    return lines
end

return function(arguments: { string }, note: (line: string) -> ()): ()
    local bytes: buffer = server.get(`/generate.rbxm?{table.concat(arguments, "&")}`)
    note(`fetched {buffer.len(bytes)} bytes`)

    local deserialized = measure.run(function(): { Instance }
        return serializationService:DeserializeInstancesAsync(bytes)
    end)
    note(`deserialize: {measure.describe(deserialized)}`)

    local roots: { Instance } = deserialized.value
    local parented = measure.run(function(): nil
        for _, root in roots do
            root.Parent = workspace
        end

        return nil
    end)
    note(`parent: {measure.describe(parented)}`)

    for _, root in roots do
        for _, line in arrival(root) do
            note(line)
        end
        root:Destroy()
    end
end
