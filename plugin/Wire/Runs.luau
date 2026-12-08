--!strict
local runs = {}

function runs.expand(folded: { number }): { number }
    local ids: { number } = {}
    for at = 1, #folded, 2 do
        local start: number = folded[at]
        local count: number = folded[at + 1]
        for step = 0, count - 1 do
            table.insert(ids, if start > 0 then start + step else start)
        end
    end

    return ids
end

return runs
