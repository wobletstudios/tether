--!strict
local flux = require("../Packages/Flux")

export type Colors = {
    isDark: flux.Computed<boolean>,

    background: flux.Computed<Color3>,
    cardBackground: flux.Computed<Color3>,
    border: flux.Computed<Color3>,

    text: flux.Computed<Color3>,
    brightText: flux.Computed<Color3>,
    subText: flux.Computed<Color3>,

    buttonText: flux.Computed<Color3>,
    buttonHover: flux.Computed<Color3>,

    success: flux.Computed<Color3>,
    caution: flux.Computed<Color3>,
    danger: flux.Computed<Color3>,
}

-- The logos in images/ are drawn in this red; change them together.
local WHITE: Color3 = Color3.fromRGB(255, 255, 255)
local BRAND_TOP: Color3 = Color3.fromHex("#D83740")
local BRAND_BOTTOM: Color3 = Color3.fromHex("#B50007")

local FONTS: string = "rbxasset://fonts/families"
local NO_COLORS: string = "[Tether]: no colours here; build this under theme.provide"

local context: flux.Context<Colors?> = flux.context(nil :: Colors?)

local theme = {
    white = WHITE,

    brandGradient = ColorSequence.new(BRAND_TOP, BRAND_BOTTOM),
    onBrand = WHITE,

    mainFont = Font.new(`{FONTS}/Montserrat.json`, Enum.FontWeight.Medium),
    boldFont = Font.new(`{FONTS}/Montserrat.json`, Enum.FontWeight.Bold),
    codeFont = Font.new(`{FONTS}/RobotoMono.json`),

    smallTextSize = 13,
    bodyTextSize = 15,
    mediumTextSize = 16,
    titleTextSize = 22,

    cornerRadius = UDim.new(0, 5),
    stroke = 1,

    padding = 16,
    sectionGap = 16,
    rowGap = 6,
    cardPadding = 12,
    buttonHeight = 34,

    hoverAlpha = 0.1,
    hoverSpeed = 31,

    tintTransparency = 0.85,
}

function theme.provide(scope: flux.Scope, colors: Colors): ()
    context:provide(scope, colors)
end

function theme.colors(scope: flux.Scope): Colors
    local colors: Colors? = context:consume(scope)
    if not colors then
        error(NO_COLORS, 2)
    end

    return colors
end

return theme
