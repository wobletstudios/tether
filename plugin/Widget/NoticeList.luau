--!strict
local flux = require("../Packages/Flux")
local theme = require("./Theme")
local wrappedText = require("./Components/WrappedText")

export type Level = "info" | "warn" | "error"

export type Notice = { level: Level, text: string }

export type Props = {
    notices: flux.UsedAs<{ Notice }>,

    layoutOrder: number?,
}

local GAP: number = 6

local function noticeList(scope: flux.Scope, props: Props): Frame
    local colors: theme.Colors = theme.colors(scope)

    local tones: { [Level]: flux.Computed<Color3> } = {
        info = colors.text,
        warn = colors.caution,
        error = colors.danger,
    }

    return scope:element "Frame" {
        Name = "Notices",
        LayoutOrder = props.layoutOrder,

        AutomaticSize = Enum.AutomaticSize.Y,
        Size = UDim2.fromScale(1, 0),

        scope:element "UIListLayout" {
            Padding = UDim.new(0, GAP),
        },

        scope:element "Frame" {
            Name = "Divider",
            LayoutOrder = 0,

            Size = UDim2.new(1, 0, 0, theme.stroke),

            BackgroundColor3 = colors.border,
            BackgroundTransparency = 0,
        },

        scope:computed(function(use: flux.Use, inner: flux.Scope): { Instance }
            local shown: { Notice } = use(props.notices)

            local rows: { Instance } = {}
            for index = #shown, 1, -1 do
                local notice: Notice = shown[index]
                table.insert(rows, wrappedText(inner, {
                    layoutOrder = #shown - index + 1,

                    text = notice.text,
                    font = theme.mainFont,
                    size = theme.smallTextSize,
                    color = tones[notice.level],
                }))
            end

            return rows
        end),
    }
end

return noticeList
