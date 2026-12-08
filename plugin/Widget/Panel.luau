--!strict
local facts = require("./Facts")
local flux = require("../Packages/Flux")
local header = require("./Header")
local noticeList = require("./NoticeList")
local serverList = require("./ServerList")
local textButton = require("./Components/TextButton")
local theme = require("./Theme")

export type Props = {
    status: flux.UsedAs<header.Status>,
    project: flux.UsedAs<string?>,
    mode: flux.UsedAs<string?>,
    bound: flux.UsedAs<number>,
    servers: flux.UsedAs<{ serverList.Server }>,
    notices: flux.UsedAs<{ noticeList.Notice }>,

    connect: (port: number) -> (),
    disconnect: () -> (),
}

local SCROLL_BAR_THICKNESS: number = 6
local SCROLL_BAR_TRANSPARENCY: number = 0.65

local DISCONNECT: string = "Disconnect"

local function panel(scope: flux.Scope, props: Props): Frame
    local colors: theme.Colors = theme.colors(scope)

    local looking: flux.Computed<boolean> = scope:computed(function(use: flux.Use): boolean
        local status: header.Status = use(props.status)
        return status == "offline" or status == "searching"
    end)

    local barSpace: number = theme.buttonHeight + theme.padding * 2

    return scope:element "Frame" {
        Name = "Tether",

        BackgroundColor3 = colors.background,
        BackgroundTransparency = 0,

        scope:element "ScrollingFrame" {
            Name = "Body",

            AnchorPoint = Vector2.zero,
            Position = UDim2.new(),
            Size = scope:computed(function(use: flux.Use): UDim2
                return UDim2.new(1, 0, 1, if use(looking) then 0 else -barSpace)
            end),

            AutomaticCanvasSize = Enum.AutomaticSize.Y,
            CanvasSize = UDim2.new(),
            ScrollingDirection = Enum.ScrollingDirection.Y,

            VerticalScrollBarInset = Enum.ScrollBarInset.ScrollBar,
            ScrollBarThickness = SCROLL_BAR_THICKNESS,
            ScrollBarImageColor3 = colors.brightText,
            ScrollBarImageTransparency = SCROLL_BAR_TRANSPARENCY,

            scope:element "UIPadding" {
                PaddingTop = UDim.new(0, theme.padding),
                PaddingBottom = UDim.new(0, theme.padding),
                PaddingLeft = UDim.new(0, theme.padding),
                PaddingRight = UDim.new(0, theme.padding),
            },

            scope:element "UIListLayout" {
                Padding = UDim.new(0, theme.sectionGap),
            },

            header(scope, {
                layoutOrder = 1,

                status = props.status,
            }),

            facts(scope, {
                layoutOrder = 2,

                project = props.project,
                mode = props.mode,
                inStep = scope:computed(function(use: flux.Use): number?
                    local status: header.Status = use(props.status)
                    local bound: number = use(props.bound)
                    local counting: boolean = status == "live" or (status == "syncing" and bound > 0)
                    return if counting then bound else nil
                end),
            }),

            scope:hydrate(serverList(scope, {
                layoutOrder = 3,

                servers = props.servers,
                connect = props.connect,
            })) {
                Visible = looking,
            },

            scope:hydrate(noticeList(scope, {
                layoutOrder = 4,

                notices = props.notices,
            })) {
                Visible = scope:computed(function(use: flux.Use): boolean
                    return #use(props.notices) > 0
                end),
            },
        },

        scope:element "Frame" {
            Name = "Bar",

            AnchorPoint = Vector2.new(0, 1),
            Position = UDim2.new(0, theme.padding, 1, -theme.padding),
            Size = UDim2.new(1, -theme.padding * 2, 0, theme.buttonHeight),
            Visible = scope:computed(function(use: flux.Use): boolean
                return not use(looking)
            end),

            scope:element "UIListLayout" {
                FillDirection = Enum.FillDirection.Horizontal,
                HorizontalAlignment = Enum.HorizontalAlignment.Right,
            },

            textButton(scope, {
                layoutOrder = 1,

                text = DISCONNECT,
                style = "bordered",
                activated = props.disconnect,
            }),
        },
    }
end

return panel
