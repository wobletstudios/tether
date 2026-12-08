--!strict
local changeHistoryService = game:GetService("ChangeHistoryService")
local scriptEditorService = game:GetService("ScriptEditorService")

local apply = require("./Apply")

local PATCH: string = "Tether"
local JOIN_SHOWN_AS: string = "Sync with Tether"
local BEFORE_JOIN: string = "Before syncing with Tether"

local history = {}

local joins: number = 0
local joining: string? = nil
local latestJoin: string? = nil
local joinOverwrote: { [LuaSourceContainer]: apply.Overwritten } = {}

-- Studio folds every change made outside a recording into the next recording, among them what
-- Studio and other plugins change while a place loads. An empty recording first takes those as
-- a step of their own, so the join's step holds only what the join changed.
local function setApartWhatCameBefore(): ()
    local before: string? = changeHistoryService:TryBeginRecording(BEFORE_JOIN, BEFORE_JOIN)
    if before ~= nil then
        changeHistoryService:FinishRecording(before, Enum.FinishRecordingOperation.Commit)
    end
end

function history.beginJoin(): ()
    history.endJoin()
    setApartWhatCameBefore()
    joins += 1
    local name: string = `tether join {joins}`
    joining = changeHistoryService:TryBeginRecording(name, JOIN_SHOWN_AS)
    latestJoin = if joining ~= nil then name else nil
    table.clear(joinOverwrote)
end

function history.endJoin(): ()
    local recording: string? = joining
    joining = nil
    if recording ~= nil then
        changeHistoryService:FinishRecording(recording, Enum.FinishRecordingOperation.Commit)
    end
end

function history.recorded<T>(change: () -> T): T
    if joining ~= nil then
        return change()
    end
    local recording: string? = changeHistoryService:TryBeginRecording(PATCH, PATCH)
    local changed: boolean, result: any = pcall(change)
    if recording ~= nil then
        changeHistoryService:FinishRecording(recording, Enum.FinishRecordingOperation.Commit)
    end
    if not changed then
        error(result, 0)
    end

    return result
end

function history.overwrote(sources: { [LuaSourceContainer]: apply.Overwritten }): ()
    if joining == nil then
        return
    end
    for script, overwritten in sources do
        local earlier: apply.Overwritten? = joinOverwrote[script]
        joinOverwrote[script] = {
            before = if earlier ~= nil then earlier.before else overwritten.before,
            after = overwritten.after,
        }
    end
end

-- Studio's undo history does not hold script sources, so undoing a join cannot put back the
-- sources it overwrote: they are put back here, unless the script was edited since.
local function putBackSources(): ()
    for script, overwritten in joinOverwrote do
        if (script :: any).Source ~= overwritten.after then
            continue
        end
        local updated: boolean = pcall(function(): ()
            scriptEditorService:UpdateSourceAsync(script, function(): string
                return overwritten.before
            end)
        end)
        if not updated then
            pcall(function(): ()
                (script :: any).Source = overwritten.before
            end)
        end
    end
    table.clear(joinOverwrote)
end

function history.whenJoinIsUndone(callback: () -> ()): RBXScriptConnection
    return changeHistoryService.OnUndo:Connect(function(waypoint: string): ()
        if waypoint == latestJoin then
            latestJoin = nil
            callback()
            putBackSources()
        end
    end)
end

return history
