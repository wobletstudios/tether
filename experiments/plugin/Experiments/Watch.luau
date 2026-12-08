local serializationService = game:GetService("SerializationService")
local workspace = game:GetService("Workspace")

local server = require("../Server")

local SECONDS_WATCHED: number = 16
local SECONDS_BETWEEN_LOOKS: number = 0.1

return function(arguments: { string }, note: (line: string) -> ()): ()
    local guis: Instance = game:GetService("PluginGuiService")
    local roots: { Instance } = serializationService:DeserializeInstancesAsync(server.get(`/stored?{arguments[1] or "units"}`))
    local watching: boolean = true
    local started: number = os.clock()
    task.spawn(function(): ()
        local last: string = ""
        while watching do
            local words: { string } = {}
            for _, descendant in guis:GetDescendants() do
                if (descendant:IsA("TextLabel") or descendant:IsA("TextButton")) and descendant.Text ~= "" then
                    local text: string = descendant.Text
                    for _, word in { "Syncing", "Synced", "Reading", "Serializing", "Resolving" } do
                        if string.find(text, word) then
                            table.insert(words, text)
                            break
                        end
                    end
                    if text == "Live" then
                        table.insert(words, text)
                    end
                end
            end
            local seen: string = table.concat(words, " | ")
            if seen ~= last then
                last = seen
                note(string.format("%.1f s: %s", os.clock() - started, seen))
            end
            task.wait(SECONDS_BETWEEN_LOOKS)
        end
    end)
    task.wait(1)
    for _, root in roots do
        root.Parent = workspace
    end
    note(string.format("%.1f s: parented", os.clock() - started))
    task.wait(SECONDS_WATCHED)
    watching = false
end
