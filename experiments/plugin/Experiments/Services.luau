local server = require("../Server")

local SERVICES: { string } = {
    "Workspace",
    "Lighting",
    "ReplicatedStorage",
    "ReplicatedFirst",
    "ServerStorage",
    "ServerScriptService",
    "StarterGui",
    "StarterPack",
    "StarterPlayer",
    "SoundService",
    "Players",
    "Teams",
    "TextChatService",
    "MaterialService",
}

local LISTED_WITHOUT_COMMENT: { [string]: boolean } = { Parent = true, Name = true, Archivable = true }

return function(_arguments: { string }, note: (line: string) -> ()): ()
    local listed: { [string]: { any } } = server.table(`/properties?{table.concat(SERVICES, "&")}`)

    for _, name in SERVICES do
        local service: any = game:GetService(name)
        local readable: number = 0
        local writable: number = 0
        local surprises: { string } = {}

        for _, property in listed[name] do
            local read: boolean, value: any = pcall(function(): any
                return service[property.name]
            end)
            local written: boolean = read and pcall(function(): ()
                service[property.name] = value
            end)

            readable += if read then 1 else 0
            writable += if written then 1 else 0

            local expected: string = property.scriptability
            local found: string = if written then "ReadWrite" elseif read then "Read" else "None"
            if found ~= expected and not LISTED_WITHOUT_COMMENT[property.name] then
                table.insert(surprises, `{property.name} ({expected} in the database, {found} here)`)
            end
        end

        note(`{name}: {#listed[name]} properties in the database; {readable} readable, {writable} writable from a plugin`)
        if #surprises > 0 then
            note(`  differs from the database: {table.concat(surprises, ", ")}`)
        end
    end
end
