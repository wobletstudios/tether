local frames = require("../Frames")

return function(_arguments: { string }, note: (line: string) -> ()): ()
    note(string.format("loaded @%.3f; %d frames, longest %.0f ms", frames.loadedAt, frames.count, frames.longest * 1000))
    local total: number = 0
    for _, hitch in frames.hitches do
        total += hitch.seconds
        note(string.format("hitch @%.3f %.0f ms", hitch.at, hitch.seconds * 1000))
    end
    note(string.format("%d hitches of 50 ms or more, %.1f s in all", #frames.hitches, total))
    for _, change in frames.treeChanges do
        note(string.format("tree @%.3f %s", change.at, change.text))
    end
    for instance, described in frames.atLoad do
        local workplate: Instance? = workspace:FindFirstChild("Workplate")
        if workplate == nil or not instance:IsDescendantOf(workplate) then
            note(`gone since load: {described}; now parented to {if instance.Parent then instance.Parent:GetFullName() else "nil"}`)
        end
    end
    for _, line in frames.lines do
        note(string.format("output @%.3f %s", line.at, line.text))
    end
end
