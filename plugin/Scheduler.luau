--!strict
local SECONDS_OF_WORK_A_FRAME: number = 0.004

local resumedAt: number = os.clock()

local scheduler = {}

function scheduler.begin(): ()
    resumedAt = os.clock()
end

function scheduler.breathe(): ()
    if os.clock() - resumedAt > SECONDS_OF_WORK_A_FRAME then
        task.wait()
        resumedAt = os.clock()
    end
end

return scheduler
