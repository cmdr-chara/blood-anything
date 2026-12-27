local json = require("dkjson")
local specials = { ["-0"] = -0.0, NaN = 0/0, Infinity = math.huge, ["-Infinity"] = -math.huge }
local function decode(x)
    if type(x) ~= "table" or x == json.null then return x end
    local tag = x["$"]
    if tag == "float" then return specials[x.v] end
    if tag == "int" then
        local n = tonumber(x.v)
        assert(math.type(n) == "integer", "integer outside Lua range")
        return n
    end
    if tag == "bytes" then return require("mime").unb64(x.v) or "" end
    assert(not tag, "unsupported tag for Lua")
    for k,v in pairs(x) do x[k] = decode(v) end
    return x
end

local function tagged(tag, v)
    return {["$"] = tag, v = v}
end

local function encode(x)
    if x == nil then return json.null end
    if type(x) == "number" then
        if x ~= x then return tagged("float", "NaN") end
        if x == 0 and 1/x < 0 then return tagged("float", "-0") end
        if x == math.huge or x == -math.huge then
            return tagged("float", x < 0 and "-Infinity" or "Infinity")
        end
        if math.type(x) == "integer" and (x >= 2^53 or x <= -2^53) then
            return tagged("int", tostring(x))
        end
    elseif type(x) == "string" and not utf8.len(x) then
        return tagged("bytes", (require("mime").b64(x)))
    elseif type(x) == "table" and x ~= json.null then
        local count, kind = 0, nil
        for k,v in pairs(x) do
            kind = kind or type(k)
            assert(kind == type(k) and (kind == "number" or kind == "string"), "mixed table")
            count = count + 1
            x[k] = encode(v)
        end
        if kind == "number" then
            for i = 1,count do assert(x[i] ~= nil, "sparse array") end
        end
    end
    return x
end

local source, name, output = arg[1], arg[2], arg[3]
local args = decode(json.decode(io.read("*a"), 1, json.null).args)
local module = dofile(source)
local fn = type(module) == "table" and module[name] or _G[name]
assert(type(fn) == "function" and debug.getinfo(fn, "S").source == "@" .. source, "missing local function")
local result = table.pack(pcall(fn, table.unpack(args)))
local reply
if result[1] then
    assert(result.n <= 2, "multiple return values")
    reply = {value=encode(result[2])}
else
    reply = {error={type="LuaError", message=tostring(result[2])}}
end
local file = assert(io.open(output, "w"))
file:write(json.encode(reply))
file:close()
