-- A rendered view of the current markdown buffer in a zellij pane next to nvim (mdpane, drawn
-- by guipane), following the cursor while you type. nvim serves the page and streams the buffer
-- and the cursor to it over server-sent events; a click in the page moves the cursor.

local M = {}

local uv = vim.uv
local server, port
local clients = {}
local diagnostics_ns = vim.api.nvim_create_namespace('mdpane')
local pane -- zellij pane id of the preview
local last = { buf = nil, tick = nil, meta = nil }
-- Read once outside the server's callbacks, which cannot read vim.env.
local assets, theme

local function assets_dir()
  if vim.env.MDPANE_ASSETS then
    return vim.env.MDPANE_ASSETS
  end
  local exe = vim.fn.exepath('mdpane')
  if exe == '' then
    return nil
  end
  return vim.fn.fnamemodify(vim.fn.resolve(exe), ':h:h') .. '/share/mdpane'
end

local types = {
  html = 'text/html; charset=utf-8',
  js = 'text/javascript',
  css = 'text/css',
  svg = 'image/svg+xml',
  woff2 = 'font/woff2',
}

-- Headers for hosts whose images need credentials, set by other plugins (spec: Linear uploads).
M.headers = {}

local function sniff(data)
  if data:sub(1, 8) == '\137PNG\r\n\26\n' then
    return 'image/png'
  elseif data:sub(1, 3) == '\255\216\255' then
    return 'image/jpeg'
  elseif data:sub(1, 4) == 'GIF8' then
    return 'image/gif'
  elseif data:sub(1, 4) == 'RIFF' and data:sub(9, 12) == 'WEBP' then
    return 'image/webp'
  elseif data:find('<svg', 1, true) then
    return 'image/svg+xml'
  end
  return 'application/octet-stream'
end

local function read(path)
  local f = io.open(path, 'rb')
  if not f then
    return nil
  end
  local data = f:read('*a')
  f:close()
  return data
end

local function reply(client, code, ctype, body)
  client:write(('HTTP/1.1 %s\r\nContent-Type: %s\r\nContent-Length: %d\r\nCache-Control: no-store\r\nConnection: close\r\n\r\n'):format(code, ctype, #body))
  client:write(body, function()
    client:close()
  end)
end

local function sse(client, msg)
  if not client:is_closing() then
    client:write('data: ' .. vim.json.encode(msg) .. '\n\n')
  end
end

local function broadcast(msg)
  for client in pairs(clients) do
    sse(client, msg)
  end
end

local function is_markdown(buf)
  return vim.bo[buf].filetype == 'markdown'
end

-- The window's cursor line and where it sits in the window, as a fraction of its height.
local function cursor_msg(win)
  local line = vim.api.nvim_win_get_cursor(win)[1] - 1
  local ratio = vim.api.nvim_win_call(win, function()
    return (vim.fn.winline() - 1) / math.max(vim.api.nvim_win_get_height(win), 1)
  end)
  return { line = line, ratio = ratio }
end

local function state_msg(full)
  local buf = vim.api.nvim_get_current_buf()
  if not is_markdown(buf) then
    buf = last.buf
    if not buf or not vim.api.nvim_buf_is_valid(buf) then
      return nil
    end
  end
  local msg = {}
  local tick = vim.b[buf].changedtick
  if full or buf ~= last.buf or tick ~= last.tick then
    msg.text = table.concat(vim.api.nvim_buf_get_lines(buf, 0, -1, false), '\n')
    msg.title = vim.fn.fnamemodify(vim.api.nvim_buf_get_name(buf), ':t')
    last.buf, last.tick = buf, tick
  end
  -- Set by other plugins (spec): a heading above the text, review comments, required sections.
  local meta = {
    heading = vim.b[buf].mdpane_heading or vim.NIL,
    comments = vim.b[buf].mdpane_comments or {},
    sections = vim.b[buf].mdpane_sections or {},
    proxied = vim.tbl_keys(M.headers),
  }
  local encoded = vim.json.encode(meta)
  if full or encoded ~= last.meta then
    msg.meta = meta
    last.meta = encoded
  end
  local win = vim.fn.bufwinid(buf)
  if win ~= -1 then
    msg = vim.tbl_extend('force', msg, cursor_msg(win))
  end
  return msg
end

local function push(full)
  if next(clients) == nil then
    return
  end
  local msg = state_msg(full)
  if msg then
    broadcast(msg)
  end
end

local function focus_nvim_pane()
  local id = vim.env.ZELLIJ_PANE_ID
  if id then
    vim.system({ 'zellij', 'action', 'focus-pane-id', 'terminal_' .. id })
  end
end

local function route(client, path, query)
  if path == '/' then
    local body = read(assets .. '/index.html')
    return reply(client, '200 OK', types.html, body or 'mdpane assets not found')
  end
  if path == '/theme.css' then
    return reply(client, '200 OK', types.css, read(theme) or '')
  end
  local rel = path:match('^/assets/(.+)$')
  if rel and not rel:find('%.%.') then
    local body = read(assets .. '/' .. rel)
    if body then
      return reply(client, '200 OK', types[rel:match('%.(%w+)$')] or 'application/octet-stream', body)
    end
    return reply(client, '404 Not Found', 'text/plain', 'not found')
  end
  if path == '/events' then
    client:write('HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nCache-Control: no-store\r\nConnection: keep-alive\r\n\r\n')
    clients[client] = true
    vim.schedule(function()
      local msg = state_msg(true)
      if msg then
        sse(client, msg)
      end
    end)
    return
  end
  if path == '/jump' then
    local line = tonumber(query.line)
    vim.schedule(function()
      local buf = last.buf
      local win = buf and vim.fn.bufwinid(buf) or -1
      if line and win ~= -1 then
        vim.api.nvim_set_current_win(win)
        vim.api.nvim_win_set_cursor(win, { math.min(line + 1, vim.api.nvim_buf_line_count(buf)), 0 })
        vim.cmd('normal! ^')
      end
      focus_nvim_pane()
    end)
    return reply(client, '204 No Content', 'text/plain', '')
  end
  if path == '/proxy' and query.url then
    local host = query.url:match('^https://([^/]+)/')
    vim.schedule(function()
      local header = host and M.headers[host]
      if not header then
        return reply(client, '403 Forbidden', 'text/plain', '')
      end
      local dir = vim.fn.stdpath('cache') .. '/mdpane'
      vim.fn.mkdir(dir, 'p')
      local file = dir .. '/' .. vim.fn.sha256(query.url)
      local cached = read(file)
      if cached then
        return reply(client, '200 OK', sniff(cached), cached)
      end
      vim.system({ 'curl', '-sfL', '-H', header, '-o', file, query.url }, {}, function(res)
        local data = res.code == 0 and read(file)
        if data then
          reply(client, '200 OK', sniff(data), data)
        else
          os.remove(file)
          reply(client, '404 Not Found', 'text/plain', '')
        end
      end)
    end)
    return
  end
  if path == '/diagnostics' and query.list then
    local ok, list = pcall(vim.json.decode, query.list)
    vim.schedule(function()
      local buf = last.buf
      if not ok or not buf or not vim.api.nvim_buf_is_valid(buf) then
        return
      end
      local diagnostics = {}
      for _, d in ipairs(list) do
        table.insert(diagnostics, {
          lnum = d.line,
          col = 0,
          severity = vim.diagnostic.severity.ERROR,
          source = 'mermaid',
          message = d.message,
        })
      end
      vim.diagnostic.set(diagnostics_ns, buf, diagnostics)
    end)
    return reply(client, '204 No Content', 'text/plain', '')
  end
  if path == '/log' and query.msg then
    vim.schedule(function()
      vim.notify('mdpane: ' .. query.msg, vim.log.levels.WARN)
    end)
    return reply(client, '204 No Content', 'text/plain', '')
  end
  if path == '/open' and query.url then
    vim.schedule(function()
      vim.ui.open(query.url)
      focus_nvim_pane()
    end)
    return reply(client, '204 No Content', 'text/plain', '')
  end
  reply(client, '404 Not Found', 'text/plain', 'not found')
end

local function unescape(s)
  return (s:gsub('+', ' '):gsub('%%(%x%x)', function(h)
    return string.char(tonumber(h, 16))
  end))
end

local function accept()
  local client = uv.new_tcp()
  server:accept(client)
  local buffer = ''
  client:read_start(function(err, chunk)
    if err or not chunk then
      clients[client] = nil
      if not client:is_closing() then
        client:close()
      end
      return
    end
    buffer = buffer .. chunk
    if not buffer:find('\r\n\r\n', 1, true) then
      return
    end
    local target = buffer:match('^%u+ (%S+)')
    buffer = ''
    if not target then
      return client:close()
    end
    local path, qs = target:match('^([^?]*)%??(.*)$')
    local query = {}
    for k, v in qs:gmatch('([^&=]+)=([^&]*)') do
      query[k] = unescape(v)
    end
    route(client, path, query)
  end)
end

local function start_server()
  if server then
    return
  end
  assets = assets_dir()
  theme = (vim.env.XDG_CONFIG_HOME or (vim.env.HOME .. '/.config')) .. '/mdpane/theme.css'
  server = uv.new_tcp()
  server:bind('127.0.0.1', 0)
  server:listen(16, function(err)
    if not err then
      accept()
    end
  end)
  port = server:getsockname().port

  local group = vim.api.nvim_create_augroup('mdpane', { clear = true })
  local timer = uv.new_timer()
  vim.api.nvim_create_autocmd({ 'TextChanged', 'TextChangedI', 'TextChangedP' }, {
    group = group,
    callback = function()
      -- Typing bursts send the text once.
      timer:start(25, 0, vim.schedule_wrap(push))
    end,
  })
  vim.api.nvim_create_autocmd({ 'CursorMoved', 'CursorMovedI', 'WinScrolled', 'BufEnter', 'WinResized' }, {
    group = group,
    callback = function()
      push()
    end,
  })
  vim.api.nvim_create_autocmd('VimLeavePre', {
    group = group,
    callback = function()
      M.close()
    end,
  })
end

function M.url()
  start_server()
  return ('http://127.0.0.1:%d/'):format(port)
end

function M.is_open()
  return pane ~= nil
end

function M.open()
  if not assets_dir() then
    return vim.notify('mdpane is not installed', vim.log.levels.ERROR)
  end
  if pane then
    return
  end
  local url = M.url()
  if not vim.env.ZELLIJ then
    return vim.ui.open(url)
  end
  vim.system(
    { 'zellij', 'run', '--direction', 'right', '--name', 'preview', '--close-on-exit', '--', 'guipane', '--no-keyboard', 'mdpane', url },
    { text = true },
    function(res)
      pane = vim.trim(res.stdout or '')
      if pane == '' then
        pane = nil
      end
      vim.schedule(focus_nvim_pane)
    end
  )
end

function M.close()
  if pane then
    vim.system({ 'zellij', 'action', 'close-pane', '--pane-id', pane }):wait(2000)
    pane = nil
  end
end

function M.toggle()
  if pane then
    M.close()
  else
    M.open()
  end
end

return M
