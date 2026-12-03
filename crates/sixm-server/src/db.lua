-- SixM server: the DB script API (Lua 5.4).
-- Loaded into every server-side runtime before any resource script, with a
-- private bridge table as its only argument. The bridge is never stored in a
-- global, so resource scripts can only reach the database through `DB`.
--
-- bridge.submit(statements, transaction, callback) queues a job and returns
-- nil, or a message when it could not. `statements` is a list of
-- { wantsRows, sql, params }. The callback later runs as its own thread with
-- (nil, result) or (message).

local bridge = ...

-- Captured as locals so a script that overwrites a global cannot break this.
local type, error, rawequal = type, error, rawequal
local co_isyieldable = coroutine.isyieldable
local Wait = Wait
local submit, ready = bridge.submit, bridge.ready

local function checkStatement(what, sql, params, level)
  if type(sql) ~= 'string' then
    error(what .. ' expects the SQL as a string, got ' .. type(sql), level + 1)
  end
  if params ~= nil and type(params) ~= 'table' then
    error(what .. ' expects the parameters as a table or nil, got ' .. type(params), level + 1)
  end
end

local function checkCallback(what, callback, level)
  if callback ~= nil and type(callback) ~= 'function' then
    error(what .. ' expects the callback as a function or nil, got ' .. type(callback), level + 1)
  end
end

local function send(what, statements, transaction, callback, level)
  local err = submit(statements, transaction, callback)
  if err then error(what .. ': ' .. err, level + 1) end
end

-- Runs the caller's function, which records statements on `tx`, and returns
-- the recorded list.
local function collect(what, body, level)
  if type(body) ~= 'function' then
    error(what .. ' expects a function, got ' .. type(body), level + 1)
  end
  local statements, open = {}, true
  local tx = {}
  local function recorder(wantsRows, name)
    return function(a, b, c)
      local sql, params = a, b
      -- Accept both tx.query(sql) and tx:query(sql).
      if rawequal(a, tx) then sql, params = b, c end
      if not open then error(name .. ': the transaction was already sent', 2) end
      checkStatement(name, sql, params, 2)
      statements[#statements + 1] = { wantsRows, sql, params }
    end
  end
  tx.query = recorder(true, 'tx.query')
  tx.execute = recorder(false, 'tx.execute')
  body(tx)
  open = false
  return statements
end

-- Sends a job from inside a thread and sleeps until its answer is in.
-- `start(callback, level)` must submit the job; `level` is where its errors point.
local function await(what, start)
  if not co_isyieldable() then
    error(what .. ' can only be called where Wait can: in a thread, event handler, command, export or timeout', 3)
  end
  local done, err, result = false, nil, nil
  start(function(e, r) done, err, result = true, e, r end, 4)
  while not done do Wait(0) end
  if err then error(what .. ': ' .. err, 3) end
  return result
end

DB = {
  -- Binds SQL NULL. Needed for a NULL at the end of a parameter list, where
  -- a plain nil cannot be seen.
  NULL = bridge.null,
}

function DB.ready()
  return ready()
end

function DB.query(sql, params, callback)
  if callback == nil and type(params) == 'function' then params, callback = nil, params end
  checkStatement('DB.query', sql, params, 2)
  checkCallback('DB.query', callback, 2)
  send('DB.query', { { true, sql, params } }, false, callback, 2)
end

function DB.execute(sql, params, callback)
  if callback == nil and type(params) == 'function' then params, callback = nil, params end
  checkStatement('DB.execute', sql, params, 2)
  checkCallback('DB.execute', callback, 2)
  send('DB.execute', { { false, sql, params } }, false, callback, 2)
end

function DB.transaction(body, callback)
  checkCallback('DB.transaction', callback, 2)
  local statements = collect('DB.transaction', body, 2)
  send('DB.transaction', statements, true, callback, 2)
end

DB.await = {
  query = function(sql, params)
    checkStatement('DB.await.query', sql, params, 2)
    local result = await('DB.await.query', function(callback, level)
      send('DB.await.query', { { true, sql, params } }, false, callback, level)
    end)
    return result -- not a tail call: errors must point at the caller's line
  end,
  execute = function(sql, params)
    checkStatement('DB.await.execute', sql, params, 2)
    local result = await('DB.await.execute', function(callback, level)
      send('DB.await.execute', { { false, sql, params } }, false, callback, level)
    end)
    return result -- not a tail call: errors must point at the caller's line
  end,
  transaction = function(body)
    local statements = collect('DB.await.transaction', body, 2)
    local result = await('DB.await.transaction', function(callback, level)
      send('DB.await.transaction', statements, true, callback, level)
    end)
    return result -- not a tail call: errors must point at the caller's line
  end,
}
