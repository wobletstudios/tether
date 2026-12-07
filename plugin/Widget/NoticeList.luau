--!strict
local flux = require("../Packages/Flux")
local label = require("./Components/Label")
local theme = require("./Theme")
local wrappedText = require("./Components/WrappedText")

export type Level = "info" | "warn" | "error"

export type Notice = { level: Level, text: string }

export type Props = {
    notices: flux.UsedAs<{ Notice }>,

    layoutOrder: number?,
}

local ROW_PADDING: number = 8
local DOT_SIZE: number = 8
local DOT_TOP: number = 5
local TEXT_INDENT: number = DOT_SIZE + 8

local NOTICES: string = "Notices"

local function noticeList(scope: flux.Scope, props: Props): Frame
    local colors: theme.Colors = theme.colors(scope)

    local tones: { [Level]: flux.Computed<Color3> } = {
        info = colors.subText,
        warn = colors.caution,
        error = colors.danger,
    }

    local function row(building: flux.Scope, notice: Notice, layoutOrder: number): Frame
        local tone: flux.Computed<Color3> = tones[notice.level]

        return building:element "Frame" {
            Name = notice.level,
            LayoutOrder = layoutOrder,

            AutomaticSize = Enum.AutomaticSize.Y,
            Size = UDim2.fromScale(1, 0),

            BackgroundColor3 = tone,
            BackgroundTransparency = theme.tintTransparency,

            building:element "UICorner" { CornerRadius = theme.cornerRadius },

            building:element "UIPadding" {
                PaddingTop = UDim.new(0, ROW_PADDING),
                PaddingBottom = UDim.new(0, ROW_PADDING),
                PaddingLeft = UDim.new(0, ROW_PADDING),
                PaddingRight = UDim.new(0, ROW_PADDING),
            },

            building:element "Frame" {
                Name = "Dot",

                AnchorPoint = Vector2.zero,
                Position = UDim2.fromOffset(0, DOT_TOP),
                Size = UDim2.fromOffset(DOT_SIZE, DOT_SIZE),

                BackgroundColor3 = tone,
                BackgroundTransparency = 0,

                building:element "UICorner" {},
            },

            building:hydrate(wrappedText(building, {
                text = notice.text,
                font = theme.mainFont,
                size = theme.smallTextSize,
                color = colors.text,
            })) {
                Position = UDim2.fromOffset(TEXT_INDENT, 0),
                Size = UDim2.new(1, -TEXT_INDENT, 0, 0),
            },
        }
    end

    return scope:element "Frame" {
        Name = "Notices",
        LayoutOrder = props.layoutOrder,

        AutomaticSize = Enum.AutomaticSize.Y,
        Size = UDim2.fromScale(1, 0),

        scope:element "UIListLayout" {
            Padding = UDim.new(0, theme.rowGap),
        },

        label(scope, {
            layoutOrder = 0,

            text = NOTICES,
            font = theme.boldFont,
            size = theme.smallTextSize,
            color = colors.subText,
        }),

        scope:computed(function(use: flux.Use, inner: flux.Scope): { Instance }
            local shown: { Notice } = use(props.notices)

            local rows: { Instance } = {}
            for index = #shown, 1, -1 do
                table.insert(rows, row(inner, shown[index], #shown - index + 1))
            end

            return rows
        end),
    }
end

return noticeList
