--!strict
local SECONDS_OF_WORK_A_FRAME: number = 0.004

local resumedAt: number = os.clock()
local allowed: number = SECONDS_OF_WORK_A_FRAME

local scheduler = {}

-- Starts a stretch of work that yields once it has held a frame for `seconds`.
function scheduler.begin(seconds: number?): ()
    resumedAt = os.clock()
    allowed = seconds or SECONDS_OF_WORK_A_FRAME
end

function scheduler.breathe(): ()
    if os.clock() - resumedAt > allowed then
        task.wait()
        resumedAt = os.clock()
    end
end

return scheduler
