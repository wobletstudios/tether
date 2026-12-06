--!strict
local flux = require("../Packages/Flux")
local label = require("./Components/Label")
local textButton = require("./Components/TextButton")
local theme = require("./Theme")
local wrappedText = require("./Components/WrappedText")

export type Server = { port: number, project: string }

export type Props = {
    servers: flux.UsedAs<{ Server }>,
    connect: (port: number) -> (),

    layoutOrder: number?,
}

local ROW_HEIGHT: number = 32
local GAP: number = 8

local PORT: string = "port"
local CONNECT: string = "Connect"
local NONE_FOUND: string = "No tether server found. Run `tether serve` in your project."

local function serverList(scope: flux.Scope, props: Props): Frame
    local colors: theme.Colors = theme.colors(scope)

    local function row(building: flux.Scope, server: Server, layoutOrder: number): Frame
        return building:element "Frame" {
            Name = server.project,
            LayoutOrder = layoutOrder,

            Size = UDim2.new(1, 0, 0, ROW_HEIGHT),

            building:element "UIListLayout" {
                FillDirection = Enum.FillDirection.Horizontal,
                VerticalAlignment = Enum.VerticalAlignment.Center,
                Padding = UDim.new(0, GAP),
            },

            label(building, {
                layoutOrder = 1,

                text = server.project,
                font = theme.mainFont,
                size = theme.bodyTextSize,
                color = colors.brightText,
                truncated = true,
            }),

            label(building, {
                layoutOrder = 2,

                text = `{PORT} {server.port}`,
                font = theme.mainFont,
                size = theme.smallTextSize,
                color = colors.subText,
            }),

            textButton(building, {
                layoutOrder = 3,

                text = CONNECT,
                style = "solid",
                activated = function(): ()
                    props.connect(server.port)
                end,
            }),
        }
    end

    return scope:element "Frame" {
        Name = "Servers",
        LayoutOrder = props.layoutOrder,

        AutomaticSize = Enum.AutomaticSize.Y,
        Size = UDim2.fromScale(1, 0),

        scope:element "UIListLayout" {
            Padding = UDim.new(0, GAP),
        },

        scope:computed(function(use: flux.Use, inner: flux.Scope): { Instance }
            local found: { Server } = use(props.servers)
            if #found == 0 then
                return {
                    wrappedText(inner, {
                        text = NONE_FOUND,
                        font = theme.mainFont,
                        size = theme.bodyTextSize,
                        color = colors.subText,
                    }),
                }
            end

            local rows: { Instance } = {}
            for index, server in found do
                rows[index] = row(inner, server, index)
            end

            return rows
        end),
    }
end

return serverList
