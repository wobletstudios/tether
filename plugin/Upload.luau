--!strict
local serializationService = game:GetService("SerializationService")

local binding = require("./Binding")
local neverSynced = require("./NeverSynced")
local runs = require("./Runs")
local scheduler = require("./Scheduler")
local walk = require("./Walk")

local DESTROY: number = 0

export type Walks = { [number]: { { Instance } } }

export type Pulled = {
    header: { [string]: any },
    payload: buffer?,
    walks: Walks,
    anchors: { Instance },
}

local upload = {}

local function resolved(path: { any }): Instance?
    local at: Instance = game
    for _, step in path do
        local below: Instance?
        if at == game then
            local found: boolean, service: any = pcall(game.GetService, game, step.class)
            below = if found then service else game:FindFirstChild(step.name)
        else
            below = at:FindFirstChildOfClass(step.class) or at:FindFirstChild(step.name)
        end
        if below == nil then
            return nil
        end
        at = below
    end

    return at
end

function upload.pull(asked: any): Pulled
    local listedAnchors: { any } = {}
    local roots: { Instance } = {}
    local walks: Walks = {}
    local anchors: { Instance } = {}
    scheduler.begin()

    for _, anchor in asked.anchors do
        local instance: Instance? = resolved(anchor.path)
        local listed: { any } = {}
        local walked: { { Instance } } = {}
        if instance ~= nil then
            binding.bind(anchor.id, instance)
            table.insert(anchors, instance)
            local named: { [string]: boolean } = {}
            for _, name in anchor.names do
                named[name] = true
            end
            for _, child in instance:GetChildren() do
                local isSyncedTerrain: boolean = anchor.terrain and child:IsA("Terrain")
                local leftOut: boolean = (neverSynced.is(child) and not isSyncedTerrain)
                    or neverSynced.isService(child)
                    or (anchor.open and not named[child.Name])
                if not leftOut then
                    local below = walk.of(child, neverSynced.is)
                    table.insert(listed, { name = child.Name, class = child.ClassName, shape = below.shape })
                    table.insert(walked, below.instances)
                    table.insert(roots, child)
                end
            end
        end
        walks[anchor.id] = walked
        table.insert(listedAnchors, { id = anchor.id, found = instance ~= nil, roots = listed })
    end

    local payload: buffer? = nil
    if asked.bytes and #roots > 0 then
        payload = serializationService:SerializeInstancesAsync(roots)
    end

    return {
        header = { type = "tree", anchors = listedAnchors },
        payload = payload,
        walks = walks,
        anchors = anchors,
    }
end

function upload.bind(message: any, walks: Walks): ()
    scheduler.begin()
    for _, anchor in message.anchors do
        local walked: { { Instance } } = walks[anchor.id] or {}
        for index, folded in anchor.roots do
            local instances: { Instance } = walked[index] or {}
            local ids: { number } = runs.expand(folded)
            for at, id in ids do
                local instance: Instance? = instances[at]
                if instance == nil then
                    continue
                end
                if id > 0 then
                    binding.bind(id, instance)
                elseif id == DESTROY then
                    if instance.Parent ~= nil then
                        pcall(instance.Destroy, instance)
                    end
                else
                    binding.leaveAlone(instance)
                end
                scheduler.breathe()
            end
            for at, id in ids do
                local bound: Instance? = instances[at]
                if id > 0 and bound ~= nil then
                    binding.settle(bound)
                end
                scheduler.breathe()
            end
        end
    end
end

return upload
