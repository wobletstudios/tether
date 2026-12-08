--!strict
local tree = {}

function tree.new(class: string, name: string, parent: Instance?): Instance
    local made: Instance = Instance.new(class)
    made.Name = name
    made.Parent = parent

    return made
end

function tree.names(instances: { Instance }): { string }
    local names: { string } = {}
    for index, instance in instances do
        names[index] = instance.Name
    end

    return names
end

return tree
