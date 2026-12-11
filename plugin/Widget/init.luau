--!strict
local flux = require("./Packages/Flux")
local header = require("@self/Header")
local imageIds = require("@self/ImageIds")
local noticeList = require("@self/NoticeList")
local panel = require("@self/Panel")
local serverList = require("@self/ServerList")
local studioColors = require("@self/StudioColors")
local theme = require("@self/Theme")
local toast = require("@self/Toast")

export type Status = header.Status

export type Server = serverList.Server

export type Notice = noticeList.Notice

export type View = {
    status: Status,
    project: string?,
    mode: string?,
    bound: number,
    writing: boolean,
    joining: string?,
    servers: { Server },
    notices: { Notice },
}

export type Actions = {
    connect: (port: number) -> (),
    disconnect: () -> (),
}

export type Mounted = {
    show: (view: View) -> (),
    destroy: () -> (),
}

local TOOLBAR: string = "Tether"
local BUTTON: string = "Tether"
local BUTTON_TIP: string = "Show or hide the Tether window"

local WINDOW_ID: string = "Tether"
local WINDOW_TITLE: string = "Tether"
local WINDOW_WIDTH: number = 320
local WINDOW_HEIGHT: number = 420
local WINDOW_MIN_WIDTH: number = 260
local WINDOW_MIN_HEIGHT: number = 240

local studio: Studio = settings().Studio
local coreGui: CoreGui = game:GetService("CoreGui")

local widget = {}

local function sameServers(shown: { Server }, given: { Server }): boolean
    if #shown ~= #given then
        return false
    end
    for index, server in given do
        local before: Server = shown[index]
        if before.port ~= server.port or before.project ~= server.project then
            return false
        end
    end

    return true
end

local function copiedServers(given: { Server }): { Server }
    local copied: { Server } = {}
    for index, server in given do
        copied[index] = { port = server.port, project = server.project }
    end

    return copied
end

local function sameNotices(shown: { Notice }, given: { Notice }): boolean
    if #shown ~= #given then
        return false
    end
    for index, notice in given do
        local before: Notice = shown[index]
        if before.level ~= notice.level or before.text ~= notice.text then
            return false
        end
    end

    return true
end

local function copiedNotices(given: { Notice }): { Notice }
    local copied: { Notice } = {}
    for index, notice in given do
        copied[index] = { level = notice.level, text = notice.text }
    end

    return copied
end

local function icon(studioTheme: StudioTheme): string
    return if studioTheme.Name == "Dark" then imageIds.logoOnDark else imageIds.logoOnLight
end

function widget.mount(plugin: Plugin, actions: Actions): Mounted
    local scope: flux.Scope = flux.scope()

    local toolbar: PluginToolbar = scope:insert(plugin:CreateToolbar(TOOLBAR))
    local button: PluginToolbarButton = scope:insert(toolbar:CreateButton(BUTTON, BUTTON_TIP, icon(studio.Theme)))
    button.ClickableWhenViewportHidden = true

    local window: DockWidgetPluginGui = scope:insert(plugin:CreateDockWidgetPluginGuiAsync(
        WINDOW_ID,
        DockWidgetPluginGuiInfo.new(
            Enum.InitialDockState.Float,
            false,
            false,
            WINDOW_WIDTH,
            WINDOW_HEIGHT,
            WINDOW_MIN_WIDTH,
            WINDOW_MIN_HEIGHT
        )
    ))
    window.Name = WINDOW_ID
    window.Title = WINDOW_TITLE
    window.ZIndexBehavior = Enum.ZIndexBehavior.Sibling

    local studioTheme: flux.Value<StudioTheme> = scope:value(studio.Theme)
    theme.provide(scope, studioColors(scope, studioTheme))
    scope:insert(studio.ThemeChanged:Connect(function(): ()
        studioTheme:set(studio.Theme)
        button.Icon = icon(studio.Theme)
    end))

    local status: flux.Value<Status> = scope:value("offline" :: Status) :: any
    local project: flux.Value<string?> = scope:value(nil :: string?)
    local mode: flux.Value<string?> = scope:value(nil :: string?)
    local bound: flux.Value<number> = scope:value(0)
    local joining: flux.Value<string?> = scope:value(nil :: string?)
    local servers: flux.Value<{ Server }> = scope:value({} :: { Server })
    local notices: flux.Value<{ Notice }> = scope:value({} :: { Notice })

    panel(scope, {
        status = status,
        project = project,
        mode = mode,
        bound = bound,
        servers = servers,
        notices = notices,

        connect = actions.connect,
        disconnect = actions.disconnect,
    }).Parent = window

    toast(scope, {
        status = status,
        text = joining,
    }).Parent = coreGui

    button:SetActive(window.Enabled)
    scope:insert(button.Click:Connect(function(): ()
        window.Enabled = not window.Enabled
    end))
    scope:insert(window:GetPropertyChangedSignal("Enabled"):Connect(function(): ()
        button:SetActive(window.Enabled)
    end))

    return {
        show = function(view: View): ()
            flux.batch(function(): ()
                status:set(if view.status == "live" and view.writing then "syncing" else view.status)
                project:set(view.project)
                mode:set(view.mode)
                bound:set(view.bound)
                joining:set(view.joining)
                if not sameServers(flux.peek(servers), view.servers) then
                    servers:set(copiedServers(view.servers))
                end
                if not sameNotices(flux.peek(notices), view.notices) then
                    notices:set(copiedNotices(view.notices))
                end
            end)
        end,
        destroy = function(): ()
            scope:destroy()
        end,
    }
end

return widget
