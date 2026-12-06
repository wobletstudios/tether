--!strict
local NOTHING = table.freeze({})

local written: { [any]: { [string]: any } } = setmetatable({}, { __mode = "k" }) :: any

local expect = {}

function expect.wrote(instance: any, property: string, value: any): ()
    local properties = written[instance]
    if properties == nil then
        properties = {}
        written[instance] = properties
    end
    properties[property] = if value == nil then NOTHING else value
end

function expect.explains(instance: any, property: string, value: any): boolean
    local properties = written[instance]
    if properties == nil then
        return false
    end
    local expected: any = properties[property]
    if expected == nil then
        return false
    end

    properties[property] = nil
    if next(properties) == nil then
        written[instance] = nil
    end
    if expected == NOTHING then
        return value == nil
    end

    return expected == value
end

return expect
