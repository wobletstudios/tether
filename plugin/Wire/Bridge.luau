--!strict
local httpService = game:GetService("HttpService")

local FIRST_PORT: number = 34900
local PORTS: number = 4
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

function bridge.ports(first: number?): { number }
    local ports: { number } = {}
    if first ~= nil then
        table.insert(ports, first)
    end
    for offset = 0, PORTS - 1 do
        local port: number = FIRST_PORT + offset
        if port ~= first then
            table.insert(ports, port)
        end
    end

    return ports
end

function bridge.ask(port: number): Server?
    local answered: boolean, response: any = pcall(function(): any
        return httpService:RequestAsync({ Url = `http://{HOST}:{port}/hello`, Method = "GET" })
    end)
    if not answered or response.StatusCode ~= 200 then
        return nil
    end
    local decoded: boolean, hello: any = pcall(httpService.JSONDecode, httpService, response.Body)
    if not decoded or type(hello) ~= "table" or hello.tether == nil then
        return nil
    end
    hello.port = port

    return hello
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
