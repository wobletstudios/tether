local runService = game:GetService("RunService")
local serializationService = game:GetService("SerializationService")
local workspace = game:GetService("Workspace")

local server = require("../Server")

local SECONDS_A_FRAME: number = 0.008
local MOST_IN_A_PIECE: number = 8000
local SECONDS_TO_SETTLE: number = 4
local SECONDS_FOR_AN_ACTOR_TO_LOAD: number = 5
local CLASSES_LEFT_OUT: { [string]: boolean } = { Camera = true }

type Paced = { work: number, clock: number, longest: number }

local function paced(work: (breathe: () -> ()) -> ()): Paced
    local longest: number = 0
    local watching: RBXScriptConnection = runService.Heartbeat:Connect(function(delta: number): ()
        longest = math.max(longest, delta)
    end)
    runService.Heartbeat:Wait()
    longest = 0
    local started: number = os.clock()
    local resumed: number = started
    local worked: number = 0
    work(function(): ()
        local now: number = os.clock()
        if now - resumed > SECONDS_A_FRAME then
            worked += now - resumed
            task.wait()
            resumed = os.clock()
        end
    end)
    worked += os.clock() - resumed
    local clock: number = os.clock() - started
    runService.Heartbeat:Wait()
    runService.Heartbeat:Wait()
    watching:Disconnect()

    return { work = worked, clock = clock, longest = longest }
end

local function told(name: string, result: Paced): string
    return string.format(
        "%s: %.2f s of work, %.2f s on the clock, longest frame %.0f ms",
        name,
        result.work,
        result.clock,
        result.longest * 1000
    )
end

local function workersOf(wanted: number, note: (line: string) -> ()): { Actor }
    local plugin = (script.Parent :: Instance).Parent :: Instance
    local workers: { Actor } = {}
    for index = 1, wanted do
        local worker: Instance? = plugin:FindFirstChild(if index == 1 then "ParallelWorker" else `ParallelWorker{index}`)
        if worker ~= nil and worker:IsA("Actor") and worker:GetAttribute("Loaded") == true then
            table.insert(workers, worker)
        end
    end
    note(`{#workers} actors loaded`)

    return workers
end

type Answer = { count: number, walked: number, firing: number, shared: string }

local function inActors(
    workers: { Actor },
    pieces: { Instance },
    sizes: { number },
    back: string,
    chunk: number,
    received: (given: { Instance }) -> ()
): { answers: { Answer }, clock: number, longest: number }
    local shares: { { Instance } } = {}
    local loads: { number } = {}
    for index = 1, #workers do
        shares[index] = {}
        loads[index] = 0
    end
    for index, piece in pieces do
        local least: number = 1
        for worker = 2, #workers do
            if loads[worker] < loads[least] then
                least = worker
            end
        end
        table.insert(shares[least], piece)
        loads[least] += sizes[index]
    end

    local answers: { Answer } = {}
    local hearing: { RBXScriptConnection } = {}
    for _, worker in workers do
        local results = worker:FindFirstChild("Results") :: BindableEvent
        table.insert(
            hearing,
            results.Event:Connect(function(kind: string, first: any, walked: number, firing: number, shared: string): ()
                if kind == "chunk" then
                    received(first)
                else
                    table.insert(answers, { count = first, walked = walked, firing = firing, shared = shared })
                end
            end)
        )
    end

    local longest: number = 0
    local watching: RBXScriptConnection = runService.Heartbeat:Connect(function(delta: number): ()
        longest = math.max(longest, delta)
    end)
    runService.Heartbeat:Wait()
    longest = 0
    local started: number = os.clock()
    for index, worker in workers do
        worker:SendMessage("walk", shares[index], back, chunk)
    end
    while #answers < #workers do
        runService.Heartbeat:Wait()
    end
    local clock: number = os.clock() - started
    runService.Heartbeat:Wait()
    runService.Heartbeat:Wait()
    watching:Disconnect()
    for _, connection in hearing do
        connection:Disconnect()
    end

    return { answers = answers, clock = clock, longest = longest }
end

return function(arguments: { string }, note: (line: string) -> ()): ()
    local name: string = arguments[1] or "units"
    local wanted: number = tonumber(arguments[2]) or 4
    local chunk: number = tonumber(arguments[3]) or 16000

    local roots: { Instance } = serializationService:DeserializeInstancesAsync(server.get(`/stored?{name}`))
    for _, root in roots do
        root.Parent = workspace
    end
    task.wait(SECONDS_TO_SETTLE)

    local children: { Instance } = {}
    note(told("children only", paced(function(breathe: () -> ()): ()
        local function visit(instance: Instance): ()
            table.insert(children, instance)
            breathe()
            for _, child in instance:GetChildren() do
                visit(child)
            end
        end
        for _, root in roots do
            visit(root)
        end
    end)))
    note(`{#children} instances`)

    note(told("children, class and Archivable", paced(function(breathe: () -> ()): ()
        local seen: { Instance } = {}
        local function visit(instance: Instance): ()
            table.insert(seen, instance)
            breathe()
            for _, child in instance:GetChildren() do
                if not child.Archivable or CLASSES_LEFT_OUT[child.ClassName] then
                    continue
                end
                visit(child)
            end
        end
        for _, root in roots do
            visit(root)
        end
    end)))

    local instances: { Instance } = {}
    local parent: { number } = {}
    local size: { number } = {}
    note(told("the same with parent and size kept", paced(function(breathe: () -> ()): ()
        local function visit(instance: Instance, above: number): ()
            local at: number = #instances + 1
            instances[at] = instance
            parent[at] = above
            size[at] = 1
            breathe()
            local held: number = 1
            for _, child in instance:GetChildren() do
                if not child.Archivable or CLASSES_LEFT_OUT[child.ClassName] then
                    continue
                end
                local childAt: number = #instances + 1
                visit(child, at)
                held += size[childAt]
            end
            size[at] = held
        end
        for _, root in roots do
            visit(root, 0)
        end
    end)))

    note(told("binding alone, two table writes each", paced(function(breathe: () -> ()): ()
        local ids: { [Instance]: number } = {}
        local bound: { [number]: Instance } = {}
        for at, instance in instances do
            ids[instance] = -at
            bound[-at] = instance
            breathe()
        end
    end)))

    local pieces: { Instance } = {}
    local sizes: { number } = {}
    local at: number = 1
    while at <= #instances do
        if size[at] <= MOST_IN_A_PIECE then
            table.insert(pieces, instances[at])
            table.insert(sizes, size[at])
            at += size[at]
        else
            at += 1
        end
    end
    note(`{#pieces} subtrees of at most {MOST_IN_A_PIECE}`)

    local flat: { Instance } = {}
    note(told("GetDescendants of each subtree", paced(function(breathe: () -> ()): ()
        for _, piece in pieces do
            table.insert(flat, piece)
            local below: { Instance } = piece:GetDescendants()
            table.move(below, 1, #below, #flat + 1, flat)
            breathe()
        end
    end)))
    local inOrder: number = 0
    local next: number = 1
    for _, instance in flat do
        while next <= #instances and instances[next] ~= instance do
            next += 1
        end
        if next <= #instances then
            inOrder += 1
            next += 1
        end
    end
    note(`{#flat} instances listed, {inOrder} of them in the order the recursion walked`)

    note(told("recursion that also binds", paced(function(breathe: () -> ()): ()
        local ids: { [Instance]: number } = {}
        local bound: { [number]: Instance } = {}
        local seen: { Instance } = {}
        local above: { number } = {}
        local held: { number } = {}
        local function visit(instance: Instance, over: number): ()
            local place: number = #seen + 1
            seen[place] = instance
            above[place] = over
            held[place] = 1
            ids[instance] = -place
            bound[-place] = instance
            breathe()
            local total: number = 1
            for _, child in instance:GetChildren() do
                if ids[child] ~= nil or not child.Archivable or CLASSES_LEFT_OUT[child.ClassName] then
                    continue
                end
                local childAt: number = #seen + 1
                visit(child, place)
                total += held[childAt]
            end
            held[place] = total
        end
        for _, root in roots do
            visit(root, 0)
        end
    end)))

    local flatCount: number = 0
    note(told("GetDescendants of each subtree that also binds and keeps parent and size", paced(function(breathe: () -> ()): ()
        local ids: { [Instance]: number } = {}
        local bound: { [number]: Instance } = {}
        local seen: { Instance } = {}
        local above: { number } = {}
        local held: { number } = {}
        local count: number = 0
        local function take(instance: Instance, over: number): ()
            count += 1
            seen[count] = instance
            above[count] = over
            held[count] = 1
            ids[instance] = -count
            bound[-count] = instance
        end
        for _, piece in pieces do
            local first: number = count + 1
            take(piece, 0)
            for _, instance in piece:GetDescendants() do
                local over: number? = ids[instance.Parent :: Instance]
                if
                    over == nil
                    or -over < first
                    or ids[instance] ~= nil
                    or not instance.Archivable
                    or CLASSES_LEFT_OUT[instance.ClassName]
                then
                    continue
                end
                take(instance, -over)
                breathe()
            end
            for place = count, first + 1, -1 do
                held[above[place]] += held[place]
            end
            breathe()
        end
        flatCount = count
    end)))
    note(`{flatCount} instances taken that way`)

    local workers: { Actor } = workersOf(wanted, note)
    for _, back in { "shared", "nothing", "refs" } do
        local got: number = 0
        local receiving: number = 0
        local ran = inActors(workers, pieces, sizes, back, chunk, function(given: { Instance }): ()
            local before: number = os.clock()
            got += #given
            receiving += os.clock() - before
        end)
        local walked: number, longestWalk: number, firing: number, count: number = 0, 0, 0, 0
        for _, answer in ran.answers do
            walked += answer.walked
            longestWalk = math.max(longestWalk, answer.walked)
            firing += answer.firing
            count += answer.count
            if back == "shared" then
                note(answer.shared)
            end
        end
        note(
            string.format(
                "%d actors, sending back %s: %d walked, %.2f s of walking in all, slowest actor %.2f s, firing %.2f s, %d references received, %.2f s on the clock, longest frame %.0f ms",
                #workers,
                back,
                count,
                walked,
                longestWalk,
                firing,
                got,
                ran.clock,
                ran.longest * 1000
            )
        )
    end
end
