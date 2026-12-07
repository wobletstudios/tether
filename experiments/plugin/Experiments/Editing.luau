local runService = game:GetService("RunService")
local scriptEditorService = game:GetService("ScriptEditorService")
local serverStorage = game:GetService("ServerStorage")

local FRAMES_TO_WAIT_FOR_EVENTS: number = 6

return function(_arguments: { string }, note: (line: string) -> ()): ()
    local script: Script = Instance.new("Script")
    script.Name = "HarnessEditing"
    script.Source = "print(1)\nprint(2)\n"
    script.Parent = serverStorage

    local events: { string } = {}
    local documentChanged: RBXScriptConnection = scriptEditorService.TextDocumentDidChange:Connect(function(document: ScriptDocument): ()
        if document:GetScript() == script then
            table.insert(events, "TextDocumentDidChange")
        end
    end)
    local sourceChanged: RBXScriptConnection = script:GetPropertyChangedSignal("Source"):Connect(function(): ()
        table.insert(events, "Source changed")
    end)

    local function after(label: string, act: () -> ()): ()
        table.clear(events)
        local acted: boolean, problem: any = pcall(act)
        for _ = 1, FRAMES_TO_WAIT_FOR_EVENTS do
            runService.Heartbeat:Wait()
        end

        local heard: string = if #events == 0 then "no event" else table.concat(events, ", ")
        note(`{label}: {if acted then heard else `failed: {problem}`}`)
    end

    after("UpdateSourceAsync on a script that is not open", function(): ()
        scriptEditorService:UpdateSourceAsync(script, function(): string
            return "print(3)\n"
        end)
    end)
    note(`  then Source is the new text: {script.Source == "print(3)\n"}; GetEditorSource is: {scriptEditorService:GetEditorSource(script) == "print(3)\n"}`)

    local opened: boolean, why: string? = scriptEditorService:OpenScriptDocumentAsync(script)
    local document: ScriptDocument? = scriptEditorService:FindScriptDocument(script)
    if not opened or not document then
        note(`the script could not be opened: {why}`)
    else
        document:ForceSetSelectionAsync(1, 4)
        local line: number, character: number = document:GetSelection()
        after("UpdateSourceAsync on an open script", function(): ()
            scriptEditorService:UpdateSourceAsync(script, function(): string
                return "print(4)\nprint(5)\n"
            end)
        end)
        local lineAfter: number, characterAfter: number = document:GetSelection()
        note(`  the cursor was at {line}:{character} and is at {lineAfter}:{characterAfter}`)
        note(`  Source matches the editor straight away: {script.Source == scriptEditorService:GetEditorSource(script)}`)

        local before: string = scriptEditorService:GetEditorSource(script)
        after("an update that changes only line endings", function(): ()
            scriptEditorService:UpdateSourceAsync(script, function(old: string): string
                return (string.gsub(old, "\n", "\r\n"))
            end)
        end)
        local now: string = scriptEditorService:GetEditorSource(script)
        note(`  the editor text now holds CRLF: {string.find(now, "\r\n", 1, true) ~= nil}; it differs from before: {now ~= before}`)

        after("EditTextAsync, as typing does", function(): ()
            document:EditTextAsync("x", 1, 1, 1, 1)
        end)
        note(`  Source matches the editor straight away: {script.Source == scriptEditorService:GetEditorSource(script)}`)

        document:CloseAsync()
    end

    documentChanged:Disconnect()
    sourceChanged:Disconnect()
    script:Destroy()
end
