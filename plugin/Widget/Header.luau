--!strict
local flux = require("../Packages/Flux")
local imageIds = require("../ImageIds")
local label = require("./Components/Label")
local theme = require("./Theme")

export type Status = "searching" | "connecting" | "syncing" | "live" | "offline"

export type Props = {
    status: flux.UsedAs<Status>,

    layoutOrder: number?,
}

local HEIGHT: number = 32
local PILL_HEIGHT: number = 24
local PILL_PADDING: number = 10
local DOT_SIZE: number = 8
local LOGO_SIZE: number = 28
local LOGO_GAP: number = 8

local WORDMARK: string = "Tether"

local WORDS: { [Status]: string } = {
    searching = "Searching",
    connecting = "Connecting",
    syncing = "Syncing",
    live = "Live",
    offline = "Offline",
}

local function header(scope: flux.Scope, props: Props): Frame
    local colors: theme.Colors = theme.colors(scope)

    local tone: flux.Computed<Color3> = scope:computed(function(use: flux.Use): Color3
        local status: Status = use(props.status)
        if status == "live" then
            return use(colors.success)
        elseif status == "connecting" or status == "syncing" then
            return use(colors.caution)
        end

        return use(colors.subText)
    end)

    return scope:element "Frame" {
        Name = "Header",
        LayoutOrder = props.layoutOrder,

        Size = UDim2.new(1, 0, 0, HEIGHT),

        scope:element "UIListLayout" {
            FillDirection = Enum.FillDirection.Horizontal,
            VerticalAlignment = Enum.VerticalAlignment.Center,
            HorizontalFlex = Enum.UIFlexAlignment.SpaceBetween,
        },

        scope:element "Frame" {
            Name = "Brand",
            LayoutOrder = 1,

            AutomaticSize = Enum.AutomaticSize.XY,
            Size = UDim2.new(),

            scope:element "UIListLayout" {
                FillDirection = Enum.FillDirection.Horizontal,
                VerticalAlignment = Enum.VerticalAlignment.Center,
                Padding = UDim.new(0, LOGO_GAP),
            },

            scope:element "ImageLabel" {
                Name = "Logo",
                LayoutOrder = 1,

                Size = UDim2.fromOffset(LOGO_SIZE, LOGO_SIZE),

                Image = scope:computed(function(use: flux.Use): string
                    return if use(colors.isDark) then imageIds.logoOnDark else imageIds.logoOnLight
                end),
            },

            scope:hydrate(label(scope, {
                layoutOrder = 2,

                text = WORDMARK,
                font = theme.boldFont,
                size = theme.titleTextSize,
                color = theme.onBrand,
            })) {
                scope:element "UIGradient" { Color = theme.brandGradient },
            },
        },

        scope:element "Frame" {
            Name = "Status",
            LayoutOrder = 2,

            AutomaticSize = Enum.AutomaticSize.X,
            Size = UDim2.fromOffset(0, PILL_HEIGHT),

            BackgroundColor3 = tone,
            BackgroundTransparency = theme.tintTransparency,

            scope:element "UICorner" {},

            scope:element "UIPadding" {
                PaddingLeft = UDim.new(0, PILL_PADDING),
                PaddingRight = UDim.new(0, PILL_PADDING),
            },

            scope:element "UIListLayout" {
                FillDirection = Enum.FillDirection.Horizontal,
                VerticalAlignment = Enum.VerticalAlignment.Center,
                Padding = UDim.new(0, theme.rowGap),
            },

            scope:element "Frame" {
                Name = "Dot",
                LayoutOrder = 1,

                Size = UDim2.fromOffset(DOT_SIZE, DOT_SIZE),

                BackgroundColor3 = tone,
                BackgroundTransparency = 0,

                scope:element "UICorner" {},
            },

            label(scope, {
                layoutOrder = 2,

                text = scope:computed(function(use: flux.Use): string
                    return WORDS[use(props.status)]
                end),
                font = theme.boldFont,
                size = theme.smallTextSize,
                color = tone,
            }),
        },
    }
end

return header
