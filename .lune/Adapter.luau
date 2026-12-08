local roblox = require("@lune/roblox")
local task = require("@lune/task")

local litmus = require("../submodules/litmus/lib")
local lune = require("../submodules/litmus/lib/Adapter/Lune")

-- Lune has no Instance.fromExisting. The plugin sends its result and never reads it, so a new
-- instance of the same class stands in for the childless copy.
local function fromExisting(instance: any): any
    return roblox.Instance.new(instance.ClassName)
end

-- The plugin's modules name Roblox's globals. A chunk litmus loads sees the globals of the
-- script that loads it, so they are set here: the classes and data types Lune has, and a game
-- with real services that have none of Studio's methods or signals.
local function adapter(options: lune.Options): litmus.Adapter
    local globals: { [string]: any } = getfenv() :: any
    for name, value in roblox :: any do
        if string.match(name, "^%u") then
            globals[name] = value
        end
    end
    local game: any = roblox.Instance.new("DataModel")
    globals.Instance = { new = roblox.Instance.new, fromExisting = fromExisting }
    globals.game = game
    globals.workspace = game:GetService("Workspace")
    globals.task = task

    return lune(options)
end

return adapter
