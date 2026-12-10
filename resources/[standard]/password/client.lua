-- `login <password>`: sends the server password (the password resource on the server).
RegisterCommand('login', function(_, args)
  TriggerServerEvent('password:login', args[1] or '')
end, false)
