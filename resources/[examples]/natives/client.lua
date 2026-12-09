-- Game natives from Lua. See docs/natives.md.
--
-- The headless client has no game: IsGameAttached() is false there and a native
-- call raises an error. Every command below checks first, so this resource runs
-- in both kinds of client.

local function needGame()
  if IsGameAttached() then return true end
  print('no game is attached to this client')
  return false
end

-- `game` says where this client runs.
RegisterCommand('game', function()
  if IsGameAttached() then
    print('this client runs inside the game')
  else
    print('this client is headless: natives are described, not callable')
  end
end, false)

-- `native <NAME>` describes a native. It reads SixM's table, so it works anywhere.
RegisterCommand('native', function(_, args)
  local info = args[1] and GetNativeInfo(args[1])
  if not info then
    print('usage: native <NAME>   (for example: native GET_ENTITY_COORDS)')
    return
  end
  print(info.signature)
  print(('  %s, name is %s'):format(info.namespace, info.confidence))
  if not info.callable then
    print('  not callable: ' .. info.reason)
  elseif IsGameAttached() then
    print('  in this game build: ' .. tostring(DoesNativeExist(info.name)))
  end
end, false)

-- `model <name>` looks a vehicle or character model up.
RegisterCommand('model', function(_, args)
  local key = args[1] and GetModelKey(args[1])
  if not key then
    print('unknown model; try: model airgator')
    return
  end
  print(('%s is a %s, key 0x%016X'):format(GetModelName(key), GetModelKind(key), key))
end, false)

-- `gametime` reads the game clock; `noon` sets it.
RegisterCommand('gametime', function()
  if not needGame() then return end
  print(('%02d:%02d in the game'):format(Natives.GET_CLOCK_HOURS(), Natives.GET_CLOCK_MINUTES()))
end, false)

RegisterCommand('noon', function()
  if not needGame() then return end
  Natives.SET_CLOCK_TIME(12, 0, 0, false)
  print('it is noon')
end, false)

-- `gamepos` compares where the game says you are with what SixM is sending.
RegisterCommand('gamepos', function()
  if not needGame() then return end
  local ped = Natives.PLAYER_PED_ID()
  local inGame = Natives.GET_ENTITY_COORDS(ped, true)
  local synced = GetLocalCoords()
  print(('game:   %.1f, %.1f, %.1f'):format(inGame.x, inGame.y, inGame.z))
  print(('synced: %.1f, %.1f, %.1f'):format(synced.x, synced.y, synced.z))
end, false)
