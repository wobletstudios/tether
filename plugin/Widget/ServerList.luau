--!strict
local card = require("./Components/Card")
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

local LINE_GAP: number = 2
local CODE_HEIGHT: number = 22
local CODE_PADDING: number = 6

local SERVERS: string = "Servers"
local PORT: string = "Port"
local CONNECT: string = "Connect"
local NONE_FOUND: string = "No tether server is running."
local RUN: string = "Run"
local COMMAND: string = "tether serve"
local WHERE: string = "in your project."

local function serverList(scope: flux.Scope, props: Props): Frame
    local colors: theme.Colors = theme.colors(scope)

    local function line(building: flux.Scope, text: string, font: Font, size: number, color: flux.UsedAs<Color3>, layoutOrder: number): TextLabel
        return building:element "TextLabel" {
            LayoutOrder = layoutOrder,

            Size = UDim2.new(1, 0, 0, size + LINE_GAP * 2),

            Text = text,
            TextScaled = false,
            TextSize = size,
            FontFace = font,
            TextColor3 = color,
            TextXAlignment = Enum.TextXAlignment.Left,
            TextTruncate = Enum.TextTruncate.AtEnd,
        }
    end

    local function row(building: flux.Scope, server: Server, layoutOrder: number): Frame
        return building:hydrate(card(building, {
            name = server.project,
            horizontal = true,
            layoutOrder = layoutOrder,
        })) {
            building:element "Frame" {
                Name = "Names",
                LayoutOrder = 1,

                AutomaticSize = Enum.AutomaticSize.Y,
                Size = UDim2.fromScale(0, 0),

                building:element "UIFlexItem" { FlexMode = Enum.UIFlexMode.Fill },

                building:element "UIListLayout" {},

                line(building, server.project, theme.boldFont, theme.mediumTextSize, colors.brightText, 1),
                line(building, `{PORT} {server.port}`, theme.mainFont, theme.smallTextSize, colors.subText, 2),
            },

            textButton(building, {
                layoutOrder = 2,

                text = CONNECT,
                style = "solid",
                activated = function(): ()
                    props.connect(server.port)
                end,
            }),
        }
    end

    local function noneFound(building: flux.Scope): { Instance }
        return {
            wrappedText(building, {
                layoutOrder = 1,

                text = NONE_FOUND,
                font = theme.mainFont,
                size = theme.bodyTextSize,
                color = colors.text,
            }),

            building:element "Frame" {
                Name = "Hint",
                LayoutOrder = 2,

                AutomaticSize = Enum.AutomaticSize.Y,
                Size = UDim2.fromScale(1, 0),

                building:element "UIListLayout" {
                    FillDirection = Enum.FillDirection.Horizontal,
                    VerticalAlignment = Enum.VerticalAlignment.Center,
                    Padding = UDim.new(0, theme.rowGap),
                    Wraps = true,
                },

                label(building, {
                    layoutOrder = 1,

                    text = RUN,
                    font = theme.mainFont,
                    size = theme.bodyTextSize,
                    color = colors.subText,
                }),

                building:element "TextLabel" {
                    Name = "Command",
                    LayoutOrder = 2,

                    AutomaticSize = Enum.AutomaticSize.X,
                    Size = UDim2.fromOffset(0, CODE_HEIGHT),

                    BackgroundColor3 = colors.cardBackground,
                    BackgroundTransparency = 0,

                    Text = COMMAND,
                    TextScaled = false,
                    TextSize = theme.smallTextSize,
                    FontFace = theme.codeFont,
                    TextColor3 = colors.brightText,

                    building:element "UICorner" { CornerRadius = theme.cornerRadius },
                    building:element "UIStroke" {
                        Color = colors.border,
                        Thickness = theme.stroke,
                        ApplyStrokeMode = Enum.ApplyStrokeMode.Border,
                    },
                    building:element "UIPadding" {
                        PaddingLeft = UDim.new(0, CODE_PADDING),
                        PaddingRight = UDim.new(0, CODE_PADDING),
                    },
                },

                label(building, {
                    layoutOrder = 3,

                    text = WHERE,
                    font = theme.mainFont,
                    size = theme.bodyTextSize,
                    color = colors.subText,
                }),
            },
        }
    end

    return scope:element "Frame" {
        Name = "Servers",
        LayoutOrder = props.layoutOrder,

        AutomaticSize = Enum.AutomaticSize.Y,
        Size = UDim2.fromScale(1, 0),

        scope:element "UIListLayout" {
            Padding = UDim.new(0, theme.rowGap),
        },

        label(scope, {
            layoutOrder = 0,

            text = SERVERS,
            font = theme.boldFont,
            size = theme.smallTextSize,
            color = colors.subText,
        }),

        scope:computed(function(use: flux.Use, inner: flux.Scope): { Instance }
            local found: { Server } = use(props.servers)
            if #found == 0 then
                return noneFound(inner)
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
