-- In a gibus pane, has the pane come back on the files open here once gibus or the machine restarts.
-- At a git root without arguments, Session.vim does that (lua/session.lua).
if not vim.env.GIBUS_PANE then
  return
end

local dir = vim.fn.stdpath('state') .. '/gibus/'
local file

-- Not an editor another program opened (omp's, git's): that program is what the pane runs.
local function owns_pane()
  local parent = vim.uv.os_getppid()
  local ok, stat = pcall(vim.fn.readfile, ('/proc/%d/stat'):format(parent))
  local foreground = ok and stat[1]:match('.*%) %S+ %S+ %S+ %S+ %S+ (%S+)')
  return foreground == tostring(parent)
end

-- What `-c` and the like set up is gibus's to run again as it is.
local function only_files()
  for at = 3, #vim.v.argv do
    if vim.v.argv[at]:match('^[-+]') then
      return false
    end
  end
  return true
end

local function write()
  -- One of its own (Session.vim) is what comes back then.
  if file and vim.v.this_session == '' then
    vim.cmd.mksession({ vim.fn.fnameescape(file), bang = true })
    vim.v.this_session = ''
  end
end

local group = vim.api.nvim_create_augroup('gibus', { clear = true })
vim.api.nvim_create_autocmd('VimEnter', {
  group = group,
  callback = function()
    if vim.startswith(vim.v.this_session, dir) then
      file = vim.v.this_session
      vim.v.this_session = ''
    elseif vim.v.this_session == '' and only_files() then
      vim.fn.mkdir(dir, 'p')
      file = ('%s%d-%d.vim'):format(dir, os.time(), vim.uv.os_getpid())
    end
    if not file or not owns_pane() then
      file = nil
      return
    end
    write()
    vim.system({ 'gibus', 'resume', 'nvim', '-S', file })
  end,
})
vim.api.nvim_create_autocmd('BufReadPost', { group = group, callback = vim.schedule_wrap(write) })
vim.api.nvim_create_autocmd('VimLeavePre', {
  group = group,
  callback = function()
    -- Only the interface gets the signal: this side finds it gone.
    if vim.v.dying > 0 or #vim.api.nvim_list_uis() == 0 then
      write()
    elseif file then
      os.remove(file)
    end
  end,
})
