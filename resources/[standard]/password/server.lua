-- A server password. Convars (server.cfg, or `set` at the console):
--   password          the password ("" or unset: no password, everyone may play)
--   password_seconds  how long a joining player has to send it (default 5)
--   password_exempt   comma-separated player names let in without it (headless test clients)
-- A player sends it with the client command `login <password>` (this resource's client
-- script), which an embedding program can also run. Until then the player is pending; a
-- wrong password, or none in time, drops them. Wrong passwords are counted per address.

local pending = {}   -- player id -> this join's token while waiting for the password
local joins = 0      -- tokens: a slot id is reused, and a timer must not drop the next player in it
local early = {}     -- player id -> the password, when it came before playerJoined
local failures = {}  -- address -> wrong passwords so far

local function password() return GetConvar('password', '') end

local function exempt(name)
  for n in GetConvar('password_exempt', ''):gmatch('[^,%s]+') do
    if n == name then return true end
  end
  return false
end

local function address(id)
  return (GetPlayerEndpoint(id) or '?'):match('^(.*):%d+$') or '?'
end

-- Every byte compared, so the time taken says nothing about how much of it was right.
local function same(a, b)
  if type(a) ~= 'string' or #a ~= #b then return false end
  local diff = 0
  for i = 1, #a do diff = diff | (a:byte(i) ~ b:byte(i)) end
  return diff == 0
end

local function check(id, given)
  if same(given, password()) then
    print(('password: %s (%s) logged in'):format(GetPlayerName(id) or '?', address(id)))
    return
  end
  local ip = address(id)
  failures[ip] = (failures[ip] or 0) + 1
  print(('password: wrong password from %s (%s), %d so far'):format(GetPlayerName(id) or '?', ip, failures[ip]))
  DropPlayer(id, 'Wrong server password.')
end

AddEventHandler('playerJoined', function(id, name)
  if password() == '' or exempt(name) then early[id] = nil return end
  if early[id] ~= nil then
    local given = early[id]
    early[id] = nil
    check(id, given)
    return
  end
  joins = joins + 1
  local token = joins
  pending[id] = token
  SetTimeout(GetConvarInt('password_seconds', 5) * 1000, function()
    if pending[id] == token then
      pending[id] = nil
      print(('password: %s (%s) sent no password in time: dropped'):format(name, address(id)))
      DropPlayer(id, 'This server needs a password: login <password>.')
    end
  end)
end)

RegisterNetEvent('password:login', function(given)
  local id = source
  if pending[id] then
    pending[id] = nil
    check(id, given)
  else
    -- Before playerJoined (a client can send it as soon as it is connected): kept for it.
    early[id] = type(given) == 'string' and given or ''
  end
end)

AddEventHandler('playerDropped', function()
  pending[source] = nil
  early[source] = nil
end)
