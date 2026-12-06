--!strict
local HEADER_LENGTH_BYTES: number = 4

export type Frame = {
    header: string,
    payload: buffer?,
}

local frame = {}

function frame.encode(header: string, payload: buffer?): string
    local start: string = string.pack("<I4", #header) .. header
    if payload == nil then
        return start
    end

    return start .. buffer.tostring(payload)
end

function frame.decode(message: string): Frame
    if #message < HEADER_LENGTH_BYTES then
        error("a message is shorter than its length prefix", 0)
    end
    local length: number = string.unpack("<I4", message) :: number
    local headerEnd: number = HEADER_LENGTH_BYTES + length
    if #message < headerEnd then
        error("a message is shorter than its header says", 0)
    end

    local payload: buffer? = nil
    if #message > headerEnd then
        payload = buffer.fromstring(string.sub(message, headerEnd + 1))
    end

    return {
        header = string.sub(message, HEADER_LENGTH_BYTES + 1, headerEnd),
        payload = payload,
    }
end

return frame
