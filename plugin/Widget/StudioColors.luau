--!strict
local flux = require("../Packages/Flux")
local theme = require("./Theme")

local DARK: string = "Dark"

local SUCCESS_ON_DARK: string = "#66DA85"
local SUCCESS_ON_LIGHT: string = "#007F38"
local CAUTION_ON_DARK: string = "#FCAA2B"
local CAUTION_ON_LIGHT: string = "#905C00"
local DANGER_ON_DARK: string = "#FF9DAF"
local DANGER_ON_LIGHT: string = "#B03557"

local function studioColors(scope: flux.Scope, studioTheme: flux.UsedAs<StudioTheme>): theme.Colors
    local isDark: flux.Computed<boolean> = scope:computed(function(use: flux.Use): boolean
        return use(studioTheme).Name == DARK
    end)

    local function color(guide: Enum.StudioStyleGuideColor, modifier: Enum.StudioStyleGuideModifier?): flux.Computed<Color3>
        return scope:computed(function(use: flux.Use): Color3
            return use(studioTheme):GetColor(guide, modifier)
        end)
    end

    local function byTheme(dark: string, light: string): flux.Computed<Color3>
        return scope:computed(function(use: flux.Use): Color3
            return Color3.fromHex(if use(isDark) then dark else light)
        end)
    end

    return {
        isDark = isDark,

        background = color(Enum.StudioStyleGuideColor.MainBackground),
        cardBackground = color(Enum.StudioStyleGuideColor.InputFieldBackground),
        border = color(Enum.StudioStyleGuideColor.CheckedFieldBorder, Enum.StudioStyleGuideModifier.Disabled),

        text = color(Enum.StudioStyleGuideColor.MainText),
        brightText = color(Enum.StudioStyleGuideColor.BrightText),
        subText = color(Enum.StudioStyleGuideColor.SubText),

        buttonText = color(Enum.StudioStyleGuideColor.ButtonText),
        buttonHover = color(Enum.StudioStyleGuideColor.ButtonText, Enum.StudioStyleGuideModifier.Selected),

        success = byTheme(SUCCESS_ON_DARK, SUCCESS_ON_LIGHT),
        caution = byTheme(CAUTION_ON_DARK, CAUTION_ON_LIGHT),
        danger = byTheme(DANGER_ON_DARK, DANGER_ON_LIGHT),
    }
end

return studioColors
