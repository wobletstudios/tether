return function(arguments: { string }, note: (line: string) -> ()): ()
    local chunk: ((...any) -> ...any)?, problem: string? = loadstring(arguments[1])
    if chunk == nil then
        error(problem, 0)
    end
    chunk(note)
end
