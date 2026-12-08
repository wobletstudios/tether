local workspace = game:GetService("Workspace")

return function(arguments: { string }, note: (line: string) -> ()): ()
    local names: { string } = {}
    for _, child in workspace:GetChildren() do
        table.insert(names, `{child.Name} ({#child:GetDescendants()} below)`)
    end
    note(`Workspace holds: {table.concat(names, ", ")}`)
    local found: Instance? = workspace:FindFirstChild(arguments[1] or "FromFiles")
    if found == nil then
        note("not found")
        return
    end
    for _, descendant in found:GetDescendants() do
        local pointed: { string } = {}
        for _, property in { "Part0", "Part1", "Value" } do
            local read: boolean, value: any = pcall(function(): any
                return (descendant :: any)[property]
            end)
            if read and typeof(value) == "Instance" then
                table.insert(pointed, `{property} -> {value:GetFullName()}`)
            end
        end
        note(`{descendant:GetFullName()} [{descendant.ClassName}] {table.concat(pointed, ", ")}`)
    end
end
