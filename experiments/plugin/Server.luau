local httpService = game:GetService("HttpService")

export type Offer = {
    experiment: string,
    arguments: { string },
}

export type Window = {
    client: string,
    marker: string,
    launchKeyOnFirstLine: string,
    launchKey: string,
}

export type Outcome = {
    ok: boolean,
    lines: { string },
}

type Method = "GET" | "POST"

local ROOT: string = "http://127.0.0.1:34890"

local function request(method: Method, route: string, body: string?): string
    local response = httpService:RequestAsync({
        Url = ROOT .. route,
        Method = method,
        Headers = if body then { ["Content-Type"] = "application/octet-stream" } else nil,
        Body = body,
    })
    if not response.Success then
        error(`{method} {route} answered {response.StatusCode}: {response.Body}`, 0)
    end

    return response.Body
end

local server = {}

function server.next(window: Window): Offer?
    local url: string = `{ROOT}/next?launch={window.launchKeyOnFirstLine}&now={window.launchKey}&client={window.client}&marker={window.marker}`
    local answered: boolean, response: any = pcall(function(): any
        return httpService:RequestAsync({ Url = url, Method = "GET" })
    end)
    if not answered or response.StatusCode ~= 200 then
        return nil
    end

    return httpService:JSONDecode(response.Body)
end

function server.get(route: string): buffer
    return buffer.fromstring(request("GET", route))
end

function server.post(route: string, bytes: buffer): string
    return request("POST", route, buffer.tostring(bytes))
end

function server.table(route: string): any
    return httpService:JSONDecode(request("GET", route))
end

function server.json(route: string, body: string): any
    return httpService:JSONDecode(request("POST", route, body))
end

function server.dump(bytes: buffer): any
    return server.json("/dump", buffer.tostring(bytes))
end

function server.result(outcome: Outcome): ()
    request("POST", "/result", httpService:JSONEncode(outcome))
end

return server
