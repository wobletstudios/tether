--!strict
local runService = game:GetService("RunService")

if runService:IsEdit() then
    local session = require("@self/Session")
    session.start(plugin)
end
