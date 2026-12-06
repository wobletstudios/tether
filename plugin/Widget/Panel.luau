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

local PADDING: number = 12
local GAP: number = 12

local SCROLL_BAR_THICKNESS: number = 6
local SCROLL_BAR_TRANSPARENCY: number = 0.65

local DISCONNECT: string = "Disconnect"

local function panel(scope: flux.Scope, props: Props): Frame
    local colors: theme.Colors = theme.colors(scope)

    local looking: flux.Computed<boolean> = scope:computed(function(use: flux.Use): boolean
        local status: header.Status = use(props.status)
        return status == "offline" or status == "searching"
    end)

    return scope:element "Frame" {
        Name = "Tether",

        BackgroundColor3 = colors.background,
        BackgroundTransparency = 0,

        scope:element "ScrollingFrame" {
            Name = "Body",

            AutomaticCanvasSize = Enum.AutomaticSize.Y,
            CanvasSize = UDim2.new(),
            ScrollingDirection = Enum.ScrollingDirection.Y,

            VerticalScrollBarInset = Enum.ScrollBarInset.ScrollBar,
            ScrollBarThickness = SCROLL_BAR_THICKNESS,
            ScrollBarImageColor3 = colors.brightText,
            ScrollBarImageTransparency = SCROLL_BAR_TRANSPARENCY,

            scope:element "UIPadding" {
                PaddingTop = UDim.new(0, PADDING),
                PaddingBottom = UDim.new(0, PADDING),
                PaddingLeft = UDim.new(0, PADDING),
                PaddingRight = UDim.new(0, PADDING),
            },

            scope:element "UIListLayout" {
                Padding = UDim.new(0, GAP),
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
                    return if use(props.status) == "live" then use(props.bound) else nil
                end),
            }),

            scope:hydrate(serverList(scope, {
                layoutOrder = 3,

                servers = props.servers,
                connect = props.connect,
            })) {
                Visible = looking,
            },

            scope:hydrate(textButton(scope, {
                layoutOrder = 4,

                text = DISCONNECT,
                style = "bordered",
                activated = props.disconnect,
            })) {
                Visible = scope:computed(function(use: flux.Use): boolean
                    return not use(looking)
                end),
            },

            scope:hydrate(noticeList(scope, {
                layoutOrder = 5,

                notices = props.notices,
            })) {
                Visible = scope:computed(function(use: flux.Use): boolean
                    return #use(props.notices) > 0
                end),
            },
        },
    }
end

return panel
