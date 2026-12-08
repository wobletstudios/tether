--!strict
local httpService = game:GetService("HttpService")

local FIRST_PORT: number = 34900
local PORTS: number = 16
local HOST: string = "127.0.0.1"

export type Server = {
    port: number,
    project: string,
    key: string,
    launch: string?,
    protocol: number,
    tether: string,
}

export type Handlers = {
    opened: () -> (),
    message: (message: string) -> (),
    closed: (why: string?) -> (),
}

export type Connection = {
    send: (message: string) -> (),
    close: () -> (),
}

local bridge = {}

function bridge.sweep(): { Server }
    local found: { Server } = {}
    local waiting: number = PORTS
    local sweeper: thread = coroutine.running()

    for offset = 0, PORTS - 1 do
        local port: number = FIRST_PORT + offset
        task.spawn(function(): ()
            local answered: boolean, response: any = pcall(function(): any
                return httpService:RequestAsync({ Url = `http://{HOST}:{port}/hello`, Method = "GET" })
            end)
            if answered and response.StatusCode == 200 then
                local decoded: boolean, hello: any = pcall(httpService.JSONDecode, httpService, response.Body)
                if decoded and type(hello) == "table" and hello.tether ~= nil then
                    hello.port = port
                    table.insert(found, hello)
                end
            end
            waiting -= 1
            if waiting == 0 and coroutine.status(sweeper) == "suspended" then
                task.spawn(sweeper)
            end
        end)
    end
    if waiting > 0 then
        coroutine.yield()
    end
    table.sort(found, function(one: Server, other: Server): boolean
        return one.port < other.port
    end)

    return found
end

function bridge.connect(port: number, handlers: Handlers): Connection
    local client: any = httpService:CreateWebStreamClient(Enum.WebStreamClientType.WebSocket, {
        Url = `ws://{HOST}:{port}/socket`,
    })
    local closed: boolean = false
    local function close(why: string?): ()
        if closed then
            return
        end
        closed = true
        pcall(client.Close, client)
        handlers.closed(why)
    end

    client.Opened:Connect(handlers.opened)
    client.MessageReceived:Connect(function(message: string): ()
        if not closed then
            handlers.message(message)
        end
    end)
    client.Closed:Connect(function(): ()
        close(nil)
    end)
    client.Error:Connect(function(_code: number, message: string): ()
        close(message)
    end)

    return {
        send = function(message: string): ()
            if not closed then
                client:Send(message)
            end
        end,
        close = function(): ()
            close(nil)
        end,
    }
end

return bridge
