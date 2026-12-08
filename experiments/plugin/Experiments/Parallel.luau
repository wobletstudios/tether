local runService = game:GetService("RunService")
local serializationService = game:GetService("SerializationService")

local measure = require("../Measure")

local FOLDERS: number = 4
local DEFAULT_PARTS: number = 20000
local SECONDS_TO_WAIT_FOR_THE_ACTOR: number = 20

local function folderOf(parts: number): Folder
    local folder: Folder = Instance.new("Folder")
    for index = 1, parts do
        local part: Part = Instance.new("Part")
        part.Name = `Part{index}`
        part.Parent = folder
    end

    return folder
end

local function rawChecks(folder: Folder, note: (line: string) -> ()): ()
    local caught: { any } = table.pack(xpcall(function(): ()
        (serializationService :: any):SerializeInstancesAsync()
    end, function(): any
        return debug.info(2, "f")
    end))
    local raw: any = caught[2]
    note(`the error handler's debug.info(2, "f") gave a {typeof(raw)}`)
    if typeof(raw) ~= "function" then
        return
    end
    local info: any = debug.info
    note(`its source is {info(raw, "s")} and its name is "{info(raw, "n")}"`)

    local called: boolean, value: any = pcall(raw, serializationService, { folder })
    if not called then
        note(`calling it on the main thread is refused: {value}`)
        return
    end
    local expected: number = buffer.len(serializationService:SerializeInstancesAsync({ folder }))
    note(`calling it on the main thread gave {buffer.len(value)} bytes; the method gives {expected}`)
end

local function overlapChecks(folders: { Folder }, note: (line: string) -> ()): ()
    local alone: number = 0
    for index, folder in folders do
        local measured = measure.run(function(): number
            return buffer.len(serializationService:SerializeInstancesAsync({ folder }))
        end)
        alone += measured.seconds
        note(`serializing folder {index} alone: {measured.value} bytes, {measure.describe(measured)}`)
    end

    local finished: number = 0
    local started: number = os.clock()
    for _, folder in folders do
        task.spawn(function(): ()
            serializationService:SerializeInstancesAsync({ folder })
            finished += 1
        end)
    end
    local beforeAnyYield: number = finished
    while finished < #folders do
        runService.Heartbeat:Wait()
    end
    local together: number = os.clock() - started
    note(
        string.format(
            "%d calls started together: %d had finished before the starter went on, all done in %.1f ms; one after another took %.1f ms",
            #folders,
            beforeAnyYield,
            together * 1000,
            alone * 1000
        )
    )
end

local function actorChecks(folder: Folder, note: (line: string) -> ()): ()
    local plugin = (script.Parent :: Instance).Parent :: Instance
    local worker: Instance? = plugin:FindFirstChild("ParallelWorker")
    if worker == nil or not worker:IsA("Actor") then
        note("the plugin holds no ParallelWorker actor")
        return
    end
    if worker:GetAttribute("Loaded") ~= true then
        note("the script inside the actor did not run")
        return
    end
    local results = worker:FindFirstChild("Results") :: BindableEvent

    local lines: { string }? = nil
    local heard: RBXScriptConnection = results.Event:Connect(function(given: { string }): ()
        lines = given
    end)
    worker:SendMessage("try", folder)
    local started: number = os.clock()
    while lines == nil and os.clock() - started < SECONDS_TO_WAIT_FOR_THE_ACTOR do
        runService.Heartbeat:Wait()
    end
    heard:Disconnect()

    if lines == nil then
        note(`the actor did not answer within {SECONDS_TO_WAIT_FOR_THE_ACTOR} s`)
        return
    end
    for _, line in lines do
        note(line)
    end
end

return function(arguments: { string }, note: (line: string) -> ()): ()
    local parts: number = tonumber(arguments[1]) or DEFAULT_PARTS
    local folders: { Folder } = {}
    for _ = 1, FOLDERS do
        table.insert(folders, folderOf(parts))
    end
    note(`{FOLDERS} folders of {parts} parts each`)

    rawChecks(folders[1], note)
    overlapChecks(folders, note)
    actorChecks(folders[1], note)

    for _, folder in folders do
        folder:Destroy()
    end
end
