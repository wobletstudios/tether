--!strict
local button = require("../../Packages/Interface/Hooks/Button")
local flux = require("../../Packages/Flux")
local highlight = require("./Highlight")
local outline = require("./Outline")
local theme = require("../Theme")

export type Style = "solid" | "bordered"

export type Props = {
    text: string,
    style: Style,
    activated: () -> (),

    layoutOrder: number?,
}

local HEIGHT: number = 28
local SIDE_PADDING: number = 12

local FILL_ALPHA: { [Style]: number } = {
    solid = 0.2,
    bordered = theme.hoverAlpha,
}

local function textButton(scope: flux.Scope, props: Props): TextButton
    local colors: theme.Colors = theme.colors(scope)
    local solid: boolean = props.style == "solid"

    local fillColor: flux.UsedAs<Color3> = if solid then theme.onBrand else colors.buttonHover
    local fillAlpha: number = FILL_ALPHA[props.style]

    local hovering: flux.Value<boolean> = scope:value(false)

    local hover: Frame = highlight(scope, {
        color = fillColor,
        opacity = scope:computed(function(use: flux.Use): number
            return if use(hovering) then fillAlpha else 0
        end),
    })

    return scope:element "TextButton" {
        Name = props.text,
        LayoutOrder = props.layoutOrder,

        AutomaticSize = Enum.AutomaticSize.X,
        Size = UDim2.fromOffset(0, HEIGHT),

        button({
            hovering = hovering,

            activated = function(): ()
                props.activated()
            end,
        }),

        if solid
            then scope:element "Frame" {
                Name = "Background",
                ZIndex = 1,

                BackgroundTransparency = 0,

                scope:element "UICorner" { CornerRadius = theme.cornerRadius },
                scope:element "UIGradient" { Color = theme.brandGradient },
            }
            else outline(scope, { zIndex = 1 }),

        scope:hydrate(hover) { ZIndex = 2 },

        scope:element "TextLabel" {
            Name = "Label",
            ZIndex = 3,

            AnchorPoint = Vector2.zero,
            Position = UDim2.new(),

            AutomaticSize = Enum.AutomaticSize.X,
            Size = UDim2.fromScale(0, 1),

            Text = props.text,
            TextScaled = false,
            TextSize = theme.bodyTextSize,
            FontFace = theme.mainFont,
            TextColor3 = if solid then theme.onBrand else colors.buttonText,

            scope:element "UIPadding" {
                PaddingLeft = UDim.new(0, SIDE_PADDING),
                PaddingRight = UDim.new(0, SIDE_PADDING),
            },

            if solid then scope:element "UIGradient" { Color = theme.onBrandGradient } else nil,
        },
    }
end

return textButton
