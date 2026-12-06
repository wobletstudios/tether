local serializationService = game:GetService("SerializationService")
local serverStorage = game:GetService("ServerStorage")

local grafts = require("../Grafts")
local measure = require("../Measure")
local server = require("../Server")

type Expected = {
    as: string,
    stored: string,
}

local COPIED: string = "refs"
local COPIES_BY_DEFAULT: number = 1000
local RENAMED: string = "nested"
local DIFFERENT_MODELS: string = "Part=3000&MeshPart=600&Decal=400&rich&mesh&groups=40"

local function loaded(words: string): Instance
    local file: buffer = server.get(`/spliced.rbxm?{words}`)
    return serializationService:DeserializeInstancesAsync(file)[1]
end

local function examine(
    words: string,
    expected: { Expected },
    stored: { [string]: buffer },
    note: (line: string) -> ()
): boolean
    local accepted: boolean, holder: any = pcall(loaded, words)
    if not accepted then
        note(`  {words}: REFUSED: {holder}`)
        return false
    end

    local whole: boolean = true
    for _, each in expected do
        local child: Instance? = holder:FindFirstChild(each.as)
        if not child then
            note(`  {each.as}: MISSING from what the engine loaded`)
            whole = false
            continue
        end
        local compared: boolean, said: any = pcall(grafts.compare, each.as, stored[each.stored], child)
        note(`  {each.as}: {if compared then said else `could not be compared: {said}`}{grafts.remarks(grafts.case(each.stored), child)}`)
    end
    pcall(function(): ()
        holder:Destroy()
    end)

    return whole
end

local function report(file: buffer, note: (line: string) -> ()): ()
    for _, line in string.split(server.post("/report", file), "\n") do
        note(`    {line}`)
    end
end

return function(arguments: { string }, note: (line: string) -> ()): ()
    if serverStorage:GetAttribute("TetherLaunch") == nil then
        error("this only runs in a place the harness built, since it fills terrain and makes parts", 0)
    end

    local stored: { [string]: buffer } = {}
    local made: { string } = {}
    note("the files, as the engine saved them:")
    for _, case in grafts.CASES do
        local built: boolean, bytes: any = pcall(case.bytes)
        if not built then
            note(`  {case.name}: could not be made here: {bytes}`)
            continue
        end
        stored[case.name] = bytes
        table.insert(made, case.name)
        note(`  {case.name}: {server.post(`/graft?{case.name}`, bytes)}`)
    end

    note("each file spliced under a folder on its own, loaded by the engine and saved again:")
    local loadable: { string } = {}
    for _, name in made do
        if examine(name, { { as = name, stored = name } }, stored, note) then
            table.insert(loadable, name)
        end
    end

    note(`every file that loaded, in one spliced file, with {COPIED} and {RENAMED} a second time under other names:`)
    local together: { Expected } = {
        { as = `{COPIED}Again`, stored = COPIED },
        { as = `{RENAMED}Renamed`, stored = RENAMED },
    }
    for _, name in loadable do
        table.insert(together, { as = name, stored = name })
    end
    examine(
        `{table.concat(loadable, "&")}&{COPIED}={COPIED}Again&{RENAMED}={RENAMED}Renamed`,
        together,
        stored,
        note
    )

    local generated: Instance = serializationService:DeserializeInstancesAsync(
        server.get(`/generate.rbxm?{DIFFERENT_MODELS}`)
    )[1]
    local groups: { Instance } = generated:GetChildren()
    local asOneFile: buffer = serializationService:SerializeInstancesAsync({ generated })
    local names: { string } = {}
    local bytesOfFiles: number = 0
    generated.Parent = workspace
    task.wait()
    for _, group in groups do
        local file: buffer = serializationService:SerializeInstancesAsync({ group })
        server.post(`/graft?{group.Name}`, file)
        stored[group.Name] = file
        bytesOfFiles += buffer.len(file)
        table.insert(names, group.Name)
    end
    local splicedGroups: buffer = server.get(`/spliced.rbxm?{table.concat(names, "&")}`)
    local loadingGroups = measure.run(function(): { Instance }
        return serializationService:DeserializeInstancesAsync(splicedGroups)
    end)
    local loadingOneFile = measure.run(function(): { Instance }
        return serializationService:DeserializeInstancesAsync(asOneFile)
    end)
    note(`{#groups} different models of {#generated:GetDescendants() - #groups} instances in all ({DIFFERENT_MODELS}):`)
    note(`  as {#groups} files: {bytesOfFiles} bytes in all`)
    note(`  spliced into one file: {buffer.len(splicedGroups)} bytes; the engine loaded it in {measure.describe(loadingGroups)}`)
    note(`  saved by the engine as one file: {buffer.len(asOneFile)} bytes; the engine loaded it in {measure.describe(loadingOneFile)}`)
    for _, name in { names[1], names[#names] } do
        local group: Instance? = loadingGroups.value[1]:FindFirstChild(name)
        if group then
            note(`  {name}: {grafts.compare(name, stored[name], group)}`)
        end
    end
    loadingGroups.value[1]:Destroy()
    loadingOneFile.value[1]:Destroy()
    generated:Destroy()

    local copies: number = tonumber(arguments[1]) or COPIES_BY_DEFAULT
    local file: buffer = server.get(`/spliced.rbxm?{COPIED}*{copies}`)
    local loading = measure.run(function(): { Instance }
        return serializationService:DeserializeInstancesAsync(file)
    end)
    local holder: Instance = loading.value[1]
    note(`{copies} copies of {COPIED} in one spliced file:`)
    note(`  {buffer.len(file)} bytes; the engine loaded it in {measure.describe(loading)}; {#holder:GetChildren()} copies arrived`)
    report(file, note)
    for _, at in { 1, copies // 2, copies } do
        local copy: Instance? = holder:FindFirstChild(`{COPIED}{at}`)
        if copy then
            note(`  {copy.Name}: {grafts.compare(copy.Name, stored[COPIED], copy)}{grafts.remarks(grafts.case(COPIED), copy)}`)
        end
    end

    local merged: buffer = serializationService:SerializeInstancesAsync({ holder })
    local again = measure.run(function(): { Instance }
        return serializationService:DeserializeInstancesAsync(merged)
    end)
    note(`the same {copies} copies, saved by the engine as one file:`)
    note(`  {buffer.len(merged)} bytes; the engine loaded it in {measure.describe(again)}`)
    report(merged, note)
    holder:Destroy()
    again.value[1]:Destroy()
end
