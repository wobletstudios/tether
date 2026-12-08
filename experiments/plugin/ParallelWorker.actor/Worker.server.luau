local serializationService = game:GetService("SerializationService")

local actor = script:GetActor() :: Actor

local caught: { any } = table.pack(xpcall(function(): ()
    (serializationService :: any):SerializeInstancesAsync()
end, function(): any
    return debug.info(2, "f")
end))
local rawSerialize: any = caught[2]

local results: BindableEvent = Instance.new("BindableEvent")
results.Name = "Results"
results.Parent = actor

actor:BindToMessageParallel("try", function(folder: Instance): ()
    local lines: { string } = {}

    local function attempt(name: string, work: () -> any): ()
        local started: number = os.clock()
        local worked: boolean, value: any = pcall(work)
        local outcome: string = if worked
            then string.format("works, gave %s in %.1f ms", tostring(value), (os.clock() - started) * 1000)
            else `refused: {value}`
        table.insert(lines, `in an actor's parallel phase, {name} {outcome}`)
    end

    attempt("reading children and their names", function(): any
        local letters: number = 0
        for _, child in folder:GetChildren() do
            letters += #child.Name
        end
        return letters
    end)
    attempt("GetDescendants", function(): any
        return #folder:GetDescendants()
    end)
    attempt("Instance.fromExisting", function(): any
        return Instance.fromExisting(folder).ClassName
    end)
    attempt("SerializeInstancesAsync called as a method", function(): any
        return buffer.len(serializationService:SerializeInstancesAsync({ folder }))
    end)
    attempt(`the raw function (a {typeof(rawSerialize)})`, function(): any
        return buffer.len(rawSerialize(serializationService, { folder }))
    end)

    task.synchronize()
    results:Fire(lines)
end)

actor:SetAttribute("Loaded", true)

local CLASSES_LEFT_OUT: { [string]: boolean } = { Camera = true }

actor:BindToMessageParallel("walk", function(roots: { Instance }, back: string, chunk: number): ()
    local started: number = os.clock()
    local instances: { Instance } = {}
    local parent: { number } = {}
    local size: { number } = {}
    local count: number = 0
    local function visit(instance: Instance, above: number): ()
        count += 1
        local at: number = count
        instances[at] = instance
        parent[at] = above
        size[at] = 1
        local held: number = 1
        for _, child in instance:GetChildren() do
            if not child.Archivable or CLASSES_LEFT_OUT[child.ClassName] then
                continue
            end
            local childAt: number = count + 1
            visit(child, at)
            held += size[childAt]
        end
        size[at] = held
    end
    for _, root in roots do
        visit(root, 0)
    end
    local walked: number = os.clock() - started

    local shared: string = "not tried"
    if back == "shared" then
        local stored: boolean, problem: any = pcall(function(): ()
            local held = SharedTable.new()
            held[1] = roots[1] :: any
        end)
        shared = if stored then "a SharedTable takes an Instance" else `a SharedTable refuses an Instance: {problem}`
    end

    task.synchronize()
    local firing: number = 0
    if back == "refs" then
        for from = 1, count, chunk do
            local before: number = os.clock()
            results:Fire("chunk", table.move(instances, from, math.min(count, from + chunk - 1), 1, {}))
            firing += os.clock() - before
            task.wait()
        end
    end
    results:Fire("done", count, walked, firing, shared)
end)
