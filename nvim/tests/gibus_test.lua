-- plugin/gibus.lua in nvims of their own, each on a terminal, with a `gibus` that notes what it is told.
local root = vim.fn.fnamemodify(debug.getinfo(1, 'S').source:sub(2), ':p:h:h')

local function setup()
  local dir = vim.fn.tempname()
  vim.fn.mkdir(dir .. '/config/nvim', 'p')
  vim.fn.mkdir(dir .. '/bin', 'p')
  vim.fn.writefile({
    'vim.o.swapfile = false',
    ("vim.fn.serverstart('%s/' .. vim.env.NAME)"):format(dir),
    ("dofile('%s/plugin/gibus.lua')"):format(root),
  }, dir .. '/config/nvim/init.lua')
  vim.fn.writefile({ '#!/bin/sh', 'shift; echo "$*" >> ' .. dir .. '/told' }, dir .. '/bin/gibus')
  vim.uv.fs_chmod(dir .. '/bin/gibus', 493)
  for _, name in ipairs({ 'a', 'b' }) do
    vim.fn.writefile({ name }, dir .. '/' .. name)
  end
  return dir
end

local function start(dir, name, command)
  local job = vim.fn.jobstart(command, {
    pty = true,
    cwd = dir,
    env = {
      NAME = name,
      GIBUS_PANE = '1',
      XDG_CONFIG_HOME = dir .. '/config',
      XDG_STATE_HOME = dir .. '/state',
      PATH = dir .. '/bin:' .. vim.env.PATH,
    },
  })
  local channel
  assert(
    vim.wait(10000, function()
      local ok, id = pcall(vim.fn.sockconnect, 'pipe', dir .. '/' .. name, { rpc = true })
      channel = ok and id or nil
      return channel and vim.rpcrequest(channel, 'nvim_eval', 'v:vim_did_enter') == 1
    end),
    'nvim did not start'
  )
  return job,
    function(expr)
      return vim.rpcrequest(channel, 'nvim_eval', expr)
    end,
    function(command_)
      vim.rpcnotify(channel, 'nvim_command', command_)
    end
end

local function told(dir)
  return vim.fn.filereadable(dir .. '/told') == 1 and vim.fn.readfile(dir .. '/told') or {}
end

local function shown(eval)
  return eval('sort(map(getwininfo(), \'fnamemodify(bufname(v:val.bufnr), ":t")\'))')
end

local function comes_back(kill)
  local dir = setup()
  local job, eval, run = start(dir, 'first', { 'nvim', 'a' })
  run('vsplit b')
  vim.wait(10000, function()
    return #shown(eval) == 2 and #told(dir) == 1
  end)
  kill(vim.fn.jobpid(job), eval('getpid()'))
  vim.fn.jobwait({ job }, 10000)
  local command = vim.split(told(dir)[1], ' ')
  eq({ 'nvim', '-S' }, vim.list_slice(command, 1, 2))
  -- It writes once its terminal's part is gone.
  vim.wait(10000, function()
    return vim.fn.filereadable(dir .. '/first') == 0 and vim.uv.fs_stat(dir .. '/first') == nil
  end)

  local again
  again, eval, run = start(dir, 'second', command)
  eq({ 'a', 'b' }, shown(eval))
  vim.wait(10000, function()
    return #told(dir) == 2
  end)
  eq(told(dir)[1], told(dir)[2], 'it keeps its file')
  run('qall')
  vim.fn.jobwait({ again }, 10000)
  vim.wait(10000, function()
    return vim.uv.fs_stat(command[3]) == nil
  end)
  eq(nil, vim.uv.fs_stat(command[3]), 'one that was left is not kept')
end

test('a pane comes back on the files open when its terminal went', function()
  comes_back(function(interface)
    vim.uv.kill(interface, 'sighup')
  end)
end)

test('and after a shutdown, which ends both of its processes', function()
  comes_back(function(interface, server)
    assert(interface ~= server)
    vim.uv.kill(server, 'sigterm')
    vim.uv.kill(interface, 'sigterm')
  end)
end)

test('an editor another program opened, or set up by commands, says nothing', function()
  for _, command in ipairs({ { 'sh', '-c', 'nvim a; true' }, { 'nvim', '-c', 'set list', 'a' } }) do
    local dir = setup()
    local job, _, run = start(dir, 'only', command)
    run('qall')
    vim.fn.jobwait({ job }, 10000)
    eq({}, told(dir), table.concat(command, ' '))
  end
end)
