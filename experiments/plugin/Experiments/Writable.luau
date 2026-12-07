--!strict
local server = require("../Server")

type Listed = { class: string, name: string, scriptability: string, classes: { string } }

local function inPlace(): { [string]: Instance }
    local found: { [string]: Instance } = {}
    for _, descendant in game:GetDescendants() do
        local named: boolean, class: any = pcall(function(): string
            return descendant.ClassName
        end)
        if named and found[class] == nil then
            found[class] = descendant
        end
    end

    return found
end

return function(_arguments: { string }, note: (line: string) -> ()): ()
    local listed: { Listed } = server.table("/unwritable") :: any
    local existing: { [string]: Instance } = inPlace()
    local made: { Instance } = {}

    local function reach(class: string): Instance?
        local created: boolean, instance: any = pcall(Instance.new, class)
        if created then
            table.insert(made, instance)
            return instance
        end
        local got: boolean, service: any = pcall(game.GetService, game, class)
        if got and service ~= nil then
            return service
        end

        return existing[class]
    end

    local writable: { string } = {}
    local readOnly: number = 0
    local unreadable: number = 0
    local unreached: { string } = {}
    for _, property in listed do
        local instance: Instance? = nil
        for _, class in property.classes do
            instance = reach(class)
            if instance ~= nil then
                break
            end
        end
        local label: string = `{property.class}.{property.name}`
        if instance == nil then
            table.insert(unreached, label)
            continue
        end
        local read: boolean, value: any = pcall(function(): any
            return (instance :: any)[property.name]
        end)
        local written: boolean = read and pcall(function(): ()
            (instance :: any)[property.name] = value
        end)
        if written then
            table.insert(writable, `{label} ({property.scriptability} in the database, on {instance.ClassName})`)
        elseif read then
            readOnly += 1
        else
            unreadable += 1
        end
    end
    for _, instance in made do
        pcall(instance.Destroy, instance)
    end

    note(`{#listed} saved properties the database says a script cannot write`)
    note(`{#writable} written from a plugin, {readOnly} only read, {unreadable} not read, {#unreached} on no instance`)
    for _, line in writable do
        note(`writable: {line}`)
    end
    if #unreached > 0 then
        note(`on no instance: {table.concat(unreached, ", ")}`)
    end
end
