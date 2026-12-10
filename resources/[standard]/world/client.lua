-- Asks for the world once it is running; 'world:state' then arrives every 2 s. Other client
-- scripts (or the program embedding this client) handle 'world:state' to apply it.
-- `world` prints the last state received.
local last

RegisterNetEvent('world:state', function(w)
  last = w
end)

RegisterCommand('world', function()
  if not last then print('world: nothing received yet') return end
  print(('world: %02d:%02d:%02d, %d ms a game minute%s, weather "%s", profile "%s"'):format(
    last.hour, last.minute, last.second, last.rate, last.frozen and ' (frozen)' or '', last.weather, last.profile))
end, false)

CreateThread(function()
  Wait(500)
  TriggerServerEvent('world:ask')
end)
