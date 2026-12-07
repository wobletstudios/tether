--!strict
local flux = require("../../Packages/Flux")
local theme = require("../Theme")

export type Props = {
    name: string,
    horizontal: boolean?,

    layoutOrder: number?,
}

local function card(scope: flux.Scope, props: Props): Frame
    local colors: theme.Colors = theme.colors(scope)
    local horizontal: boolean = props.horizontal == true

    return scope:element "Frame" {
        Name = props.name,
        LayoutOrder = props.layoutOrder,

        AutomaticSize = Enum.AutomaticSize.Y,
        Size = UDim2.fromScale(1, 0),

        BackgroundColor3 = colors.cardBackground,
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
            FillDirection = if horizontal then Enum.FillDirection.Horizontal else Enum.FillDirection.Vertical,
            VerticalAlignment = if horizontal then Enum.VerticalAlignment.Center else Enum.VerticalAlignment.Top,
            Padding = UDim.new(0, theme.rowGap),
        },
    }
end

return card
