local doCleaning = require("../DoCleaning")
local types = require("./Types")

type Node = types.Node
type Capture = types.Capture
type ScopeInternal = types.ScopeInternal
type UsedAs<T> = types.UsedAs<T>
type Unwrap<T> = types.Unwrap<T>

type Set<T> = { [T]: true }

-- Runtime
local batched: boolean = false

-- Effects that are out of date, waiting for `flush` to run them
local queued: Set<Node> = {}
local queue: { Node } = {}

-- Scratch for `push`, which calls nothing outside this file and so is never re-entered
local visited: Set<Node> = {}
local walk: { Node } = {}

-- Monotonic logical clock for node update times
local currentTime: number = 0
local function counter(): number
    local id: number = currentTime
    currentTime += 1
    return id
end

-- Tables are always treated as changed, even if the reference is identical
local function changed(old: any, new: any): boolean
    return old ~= new or typeof(new) == "table"
end

-- Dependency management
local function depend(dependent: Node, dependency: Node)
    if dependency._dead or dependent._dead then
        return
    end

    dependent._dependencies[dependency] = true
    dependency._dependents[dependent] = true
end

local function clearDependencies(node: Node): Set<Node>
    local oldDependencies = node._dependencies
    for dependency in oldDependencies do
        dependency._dependents[node] = nil
    end
    node._dependencies = {}
    return oldDependencies
end

-- Push-pull
local flush: () -> ()

local function enqueue(node: Node): ()
    if node._execution == "eager" and not queued[node] then
        queued[node] = true
        table.insert(queue, node)
    end
end

--[[
    Marks a changed node and everything downstream of it out of date, and
    queues the effects among them. The marking can't wait for `flush` as the
    effects do: a read made before then, inside a batch or a capture, would
    take a computed's old value for a current one.
]]
local function push(changedNode: Node): ()
    visited[changedNode] = true
    table.insert(walk, changedNode)

    -- Grows as dependents are found
    local index: number = 1
    while index <= #walk do
        local node: Node = walk[index]
        index += 1

        if node._dead then
            continue
        end

        -- A running node is settled by `evaluate`, once its capture has returned
        if node._status ~= "busy" then
            node._status = "invalid"
        end

        enqueue(node)

        for dependent in node._dependents do
            if not visited[dependent] then
                visited[dependent] = true
                table.insert(walk, dependent)
            end
        end
    end

    table.clear(walk)
    table.clear(visited)
end

--[[
    A node is current only while everything it read is. A dependency marked
    after the capture read it, as when the capture sets a value it used,
    leaves the node out of date and due to go again.
]]
local function settle(node: Node): ()
    for dependency in node._dependencies do
        if dependency._status ~= "current" then
            node._status = "invalid"
            enqueue(node)
            return
        end
    end

    node._status = "current"
end

local function evaluate(node: Node): ()

    -- Dead nodes silently no-op: erroring here
    -- surfaces the symptom far from the cause
    if node._dead then
        return
    end

    if node._status == "busy" then
        error("[Flux]: cyclic dependency graph detected", 0)
    end

    if node._status == "current" then
        return
    end

    local firstEvaluation: boolean = node._time == nil
    local shouldUpdate: boolean = firstEvaluation

    -- Verify a dependency has meaningfully changed
    if not firstEvaluation then
        for dependency in node._dependencies do
            evaluate(dependency)
            if dependency._time > node._checked then
                shouldUpdate = true
                break
            end
        end
    end

    if shouldUpdate then
        -- Read before updating, so a value the capture sets on itself still counts as newer
        local started: number = counter()
        node._status = "busy"

        local meaningfullyChanged: boolean = node:update()

        node._checked = started
        if firstEvaluation or meaningfullyChanged then
            node._time = counter()
        end
    end

    settle(node)

    -- Runs what the capture set, now that this node is in a consistent state
    flush()
end

function flush(): ()
    if batched or #queue == 0 then
        return
    end

    -- Taken whole, since running an effect can queue more and flush again
    local running: { Node } = queue
    queue = {}
    table.clear(queued)

    for _, node in running do
        evaluate(node)
    end
end

local function peek<T>(input: T): Unwrap<T>
    if not types.isNode(input) then
        return input
    end

    local readable: any = input
    evaluate(readable)
    
    return readable._value
end

local function batch(callback: () -> ()): ()
    local alreadyBatching: boolean = batched
    batched = true

    local ok: boolean, err: any = (xpcall :: any)(callback, debug.traceback)

    batched = alreadyBatching
    flush()

    if not ok then
        error(`[Flux]: error while executing batch callback:\n{err}`, 0)
    end
end

--[[
    Runs a capture safely. Effects release their tasks first, since they can
    hold exclusive resources. A computed keeps its until the new run succeeds,
    so its value and what that value relies on stay valid together. On failure
    the node keeps both its old dependencies and the new ones, to retry when
    any of them change.
]]
local function runCapture(node: Capture): (boolean, any)
    local oldDependencies: Set<Node> = clearDependencies(node)

    local inner: ScopeInternal = node._inner
    local previous: { any } = inner._tasks

    if node._execution == "eager" then
        doCleaning(previous)
    elseif next(previous) ~= nil then
        inner._tasks = {}
    end

    -- The effects of what the capture sets wait until it has returned
    local alreadyBatching: boolean = batched
    batched = true

    local ok: boolean, result: any = (xpcall :: any)(node._capture, debug.traceback, node._use, inner)

    batched = alreadyBatching

    if not ok then
        doCleaning(inner._tasks)
        inner._tasks = previous

        for dependency in oldDependencies do
            depend(node, dependency)
        end
    end

    -- Destroying a node mid-capture leaves `previous` for us
    if (ok and inner._tasks ~= previous) or node._dead then
        doCleaning(previous)
    end

    return ok, result
end

return {
    changed = changed,
    depend = depend,
    evaluate = evaluate,
    flush = flush,
    push = push,

    batch = batch,
    runCapture = runCapture,

    peek = peek,
    counter = counter,
}
