--!strict
local flux = require("../Packages/Flux")
local label = require("./Components/Label")
local theme = require("./Theme")

export type Props = {
    project: flux.UsedAs<string?>,
    mode: flux.UsedAs<string?>,
    inStep: flux.UsedAs<number?>,

    layoutOrder: number?,
}

type Fact = {
    name: string,
    value: flux.UsedAs<string?>,

    layoutOrder: number,
}

local ROW_HEIGHT: number = 20
local NAME_WIDTH: number = 64
local GAP: number = 4

local PROJECT: string = "Project"
local MODE: string = "Mode"
local IN_STEP: string = "In step"
local INSTANCE: string = "instance"
local INSTANCES: string = "instances"
local NOTHING: string = ""

local function facts(scope: flux.Scope, props: Props): Frame
    local colors: theme.Colors = theme.colors(scope)

    local function fact(given: Fact): Frame
        return scope:element "Frame" {
            Name = given.name,
            LayoutOrder = given.layoutOrder,

            Size = UDim2.new(1, 0, 0, ROW_HEIGHT),
            Visible = scope:computed(function(use: flux.Use): boolean
                return use(given.value) ~= nil
            end),

            scope:element "UIListLayout" {
                FillDirection = Enum.FillDirection.Horizontal,
                VerticalAlignment = Enum.VerticalAlignment.Center,
            },

            scope:hydrate(label(scope, {
                layoutOrder = 1,

                text = given.name,
                font = theme.mainFont,
                size = theme.smallTextSize,
                color = colors.subText,
            })) {
                AutomaticSize = Enum.AutomaticSize.None,
                Size = UDim2.new(0, NAME_WIDTH, 1, 0),
            },

            label(scope, {
                layoutOrder = 2,

                text = scope:computed(function(use: flux.Use): string
                    return use(given.value) or NOTHING
                end),
                font = theme.mainFont,
                size = theme.bodyTextSize,
                color = colors.text,
                truncated = true,
            }),
        }
    end

    local inStepWords: flux.Computed<string?> = scope:computed(function(use: flux.Use): string?
        local count: number? = use(props.inStep)
        if count == nil then
            return nil
        end

        return `{count} {if count == 1 then INSTANCE else INSTANCES}`
    end)

    return scope:element "Frame" {
        Name = "Facts",
        LayoutOrder = props.layoutOrder,

        AutomaticSize = Enum.AutomaticSize.Y,
        Size = UDim2.fromScale(1, 0),
        Visible = scope:computed(function(use: flux.Use): boolean
            return use(props.project) ~= nil or use(props.mode) ~= nil or use(props.inStep) ~= nil
        end),

        scope:element "UIListLayout" {
            Padding = UDim.new(0, GAP),
        },

        fact({ name = PROJECT, value = props.project, layoutOrder = 1 }),
        fact({ name = MODE, value = props.mode, layoutOrder = 2 }),
        fact({ name = IN_STEP, value = inStepWords, layoutOrder = 3 }),
    }
end

return facts
