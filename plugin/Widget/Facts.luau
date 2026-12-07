--!strict
local card = require("./Components/Card")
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
local NAME_WIDTH: number = 72

local PROJECT: string = "Project"
local MODE: string = "Mode"
local IN_STEP: string = "In step"
local INSTANCE: string = "instance"
local INSTANCES: string = "instances"
local NOTHING: string = ""

local MODE_WORDS: { [string]: string } = {
    ["two-way"] = "Two-way",
    files = "Files to Studio only",
    studio = "Studio to files only",
}

local function withSeparators(count: number): string
    local digits: string = tostring(count)
    local grouped: string = string.reverse((string.gsub(string.reverse(digits), "(%d%d%d)", "%1,")))

    return if string.sub(grouped, 1, 1) == "," then string.sub(grouped, 2) else grouped
end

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
                color = colors.brightText,
                truncated = true,
            }),
        }
    end

    local modeWords: flux.Computed<string?> = scope:computed(function(use: flux.Use): string?
        local mode: string? = use(props.mode)
        if mode == nil then
            return nil
        end

        return MODE_WORDS[mode] or mode
    end)

    local inStepWords: flux.Computed<string?> = scope:computed(function(use: flux.Use): string?
        local count: number? = use(props.inStep)
        if count == nil then
            return nil
        end

        return `{withSeparators(count)} {if count == 1 then INSTANCE else INSTANCES}`
    end)

    return scope:hydrate(card(scope, {
        name = "Facts",
        layoutOrder = props.layoutOrder,
    })) {
        Visible = scope:computed(function(use: flux.Use): boolean
            return use(props.project) ~= nil or use(props.mode) ~= nil or use(props.inStep) ~= nil
        end),

        fact({ name = PROJECT, value = props.project, layoutOrder = 1 }),
        fact({ name = MODE, value = modeWords, layoutOrder = 2 }),
        fact({ name = IN_STEP, value = inStepWords, layoutOrder = 3 }),
    }
end

return facts
