--!strict
local flux = require("../Packages/Flux")
local header = require("./Header")
local theme = require("./Theme")
local wrappedText = require("./Components/WrappedText")

export type Props = {
    status: flux.UsedAs<header.Status>,
    text: flux.UsedAs<string?>,
}

local WIDTH: number = 320
local MARGIN: number = 16
local DISPLAY_ORDER: number = 10

local function toast(scope: flux.Scope, props: Props): ScreenGui
    local colors: theme.Colors = theme.colors(scope)

    return scope:element "ScreenGui" {
        Name = "TetherToast",

        DisplayOrder = DISPLAY_ORDER,
        ZIndexBehavior = Enum.ZIndexBehavior.Sibling,
        Enabled = scope:computed(function(use: flux.Use): boolean
            return use(props.text) ~= nil
        end),

        scope:element "Frame" {
            Name = "Toast",

            AnchorPoint = Vector2.new(1, 1),
            Position = UDim2.new(1, -MARGIN, 1, -MARGIN),

            AutomaticSize = Enum.AutomaticSize.Y,
            Size = UDim2.fromOffset(WIDTH, 0),

            BackgroundColor3 = colors.background,
            BackgroundTransparency = 0,

            scope:element "UICorner" { CornerRadius = theme.cornerRadius },
            scope:element "UIStroke" { Color = colors.border, Thickness = theme.stroke },

            scope:element "UIPadding" {
                PaddingTop = UDim.new(0, theme.cardPadding),
                PaddingBottom = UDim.new(0, theme.cardPadding),
                PaddingLeft = UDim.new(0, theme.cardPadding),
                PaddingRight = UDim.new(0, theme.cardPadding),
            },

            scope:element "UIListLayout" {
                FillDirection = Enum.FillDirection.Vertical,
                Padding = UDim.new(0, theme.rowGap),
            },

            header(scope, {
                layoutOrder = 1,

                status = props.status,
            }),

            wrappedText(scope, {
                layoutOrder = 2,

                text = scope:computed(function(use: flux.Use): string
                    return use(props.text) or ""
                end),
                font = theme.mainFont,
                size = theme.bodyTextSize,
                color = colors.text,
            }),
        },
    }
end

return toast
