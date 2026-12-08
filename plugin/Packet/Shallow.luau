--!strict
local shallow = {}

function shallow.copy(instance: Instance): Instance?
    local copied: boolean, made: any = pcall(Instance.fromExisting, instance)
    if not copied then
        return nil
    end
    if instance:IsA("LuaSourceContainer") then
        made.Source = (instance :: any).Source
    end
    for name, value in instance:GetAttributes() do
        pcall(made.SetAttribute, made, name, value)
    end
    for _, tag in instance:GetTags() do
        made:AddTag(tag)
    end

    return made
end

return shallow
