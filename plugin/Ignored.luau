--!strict
-- Property changes that say nothing about the place: what Studio never saves and only the engine
-- sets, such as a sound finishing loading. The CLI lists them by the class that declares them.
local ignored = {}

local declared: { [string]: { string } } = {}
local byClass: { [string]: { [string]: boolean } } = {}

function ignored.learn(listed: { [string]: { string } }): ()
    declared = listed
    byClass = {}
end

function ignored.change(instance: Instance, property: string): boolean
    local names: { [string]: boolean }? = byClass[instance.ClassName]
    if names == nil then
        local found: { [string]: boolean } = {}
        for class, properties in declared do
            if instance:IsA(class) then
                for _, name in properties do
                    found[name] = true
                end
            end
        end
        byClass[instance.ClassName] = found
        names = found
    end

    return (names :: { [string]: boolean })[property] == true
end

return ignored
