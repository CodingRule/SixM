-- One world for every player. Convars (server.cfg, or `set` at the console):
--   world_time     "HH:MM", the time of day the clock starts at (default 08:00)
--   world_rate     ms of real time per game minute (default 2000)
--   world_frozen   1 stops the clock
--   world_weather  passed to clients as it is ("" or unset: each client keeps its own)
--   world_profile  ambience, passed to clients as it is, as "peds=10,traffic=10" ("": their own)
-- Sent as the net event 'world:state' every 2 s while anyone is online, and to each client
-- that asks ('world:ask', which this resource's client script sends on start). The console
-- command `worldtime HH:MM` sets the clock.

local function startOfDay()
  local h, m = GetConvar('world_time', '08:00'):match('^(%d+):(%d+)$')
  return ((tonumber(h) or 8) * 3600 + (tonumber(m) or 0) * 60) % 86400
end

local daySeconds = startOfDay()
local lastTick = GetGameTimer()

local function advance()
  local now = GetGameTimer()
  local rate = GetConvarInt('world_rate', 2000)
  if GetConvarInt('world_frozen', 0) == 0 and rate > 0 then
    -- One game minute (60 game seconds) per `rate` ms of real time.
    daySeconds = (daySeconds + (now - lastTick) * 60 / rate) % 86400
  end
  lastTick = now
end

local function state()
  advance()
  local s = math.floor(daySeconds)
  return {
    hour = s // 3600, minute = (s % 3600) // 60, second = s % 60,
    rate = GetConvarInt('world_rate', 2000),
    frozen = GetConvarInt('world_frozen', 0) ~= 0,
    weather = GetConvar('world_weather', ''),
    profile = GetConvar('world_profile', ''),
  }
end

RegisterNetEvent('world:ask', function()
  TriggerClientEvent('world:state', source, state())
end)

CreateThread(function()
  while true do
    Wait(2000)
    if GetNumPlayers() > 0 then
      TriggerClientEvent('world:state', -1, state())
    end
  end
end)

RegisterCommand('worldtime', function(_, args)
  local h, m = (args[1] or ''):match('^(%d+):(%d+)$')
  if h then
    daySeconds = (tonumber(h) * 3600 + tonumber(m) * 60) % 86400
    lastTick = GetGameTimer()
  end
  local s = math.floor(daySeconds)
  print(('world: %02d:%02d'):format(s // 3600, (s % 3600) // 60))
end, true)
