--!strict
export type Reference = { property: string, target: Instance }

local references = {}

function references.of(instance: Instance, refs: { [string]: { string } }): { Reference }
    local found: { Reference } = {}
    for _, property in refs[instance.ClassName] or {} do
        local read: boolean, target: any = pcall(function(): any
            return (instance :: any)[property]
        end)
        if read and typeof(target) == "Instance" then
            table.insert(found, { property = property, target = target })
        end
    end

    return found
end

return references
