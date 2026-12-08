--!strict
local values = {}

local DECODERS: { [string]: (written: any) -> any } = {
    Bool = function(written: any): any
        return written
    end,
    Int32 = function(written: any): any
        return written
    end,
    Int64 = function(written: any): any
        return written
    end,
    Float32 = function(written: any): any
        return written
    end,
    Float64 = function(written: any): any
        return written
    end,
    String = function(written: any): any
        return written
    end,
    ContentId = function(written: any): any
        return written
    end,
    Enum = function(written: any): any
        return written
    end,
    BrickColor = function(written: any): any
        return BrickColor.new(written :: number)
    end,
    Vector2 = function(written: any): any
        return Vector2.new(written[1], written[2])
    end,
    Vector3 = function(written: any): any
        return Vector3.new(written[1], written[2], written[3])
    end,
    Color3 = function(written: any): any
        return Color3.new(written[1], written[2], written[3])
    end,
    Color3uint8 = function(written: any): any
        return Color3.fromRGB(written[1], written[2], written[3])
    end,
    UDim = function(written: any): any
        return UDim.new(written[1], written[2])
    end,
    UDim2 = function(written: any): any
        return UDim2.new(written[1][1], written[1][2], written[2][1], written[2][2])
    end,
    NumberRange = function(written: any): any
        return NumberRange.new(written[1], written[2])
    end,
    Rect = function(written: any): any
        return Rect.new(written[1][1], written[1][2], written[2][1], written[2][2])
    end,
    CFrame = function(written: any): any
        local position: { number } = written.position
        local rows: { { number } } = written.orientation
        return CFrame.new(
            position[1],
            position[2],
            position[3],
            rows[1][1],
            rows[1][2],
            rows[1][3],
            rows[2][1],
            rows[2][2],
            rows[2][3],
            rows[3][1],
            rows[3][2],
            rows[3][3]
        )
    end,
}

export type Decoded = {
    known: boolean,
    value: any,
}

function values.decode(tagged: { [string]: any }): Decoded
    local kind: string?, written: any = next(tagged)
    local decoder = if kind ~= nil then DECODERS[kind] else nil
    if decoder == nil then
        return { known = false, value = nil }
    end

    return { known = true, value = decoder(written) }
end

return values
