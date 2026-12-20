-- Specs are the descriptions of Linear issues. `:Spec COD-123` pulls one into a markdown file,
-- with the rendered pane next to it and the review comments as diagnostics on the text they
-- quote; `:SpecPush` sends it back, merging what others changed in Linear meanwhile.

local M = {}

local ns = vim.api.nvim_create_namespace('spec')
local dir = vim.fn.stdpath('state') .. '/specs'

local function linear(args)
  local res = vim.system(vim.list_extend({ 'linear', '--no-input' }, args), { text = true }):wait()
  if res.code ~= 0 then
    error(vim.trim(res.stderr ~= '' and res.stderr or res.stdout), 0)
  end
  return res.stdout
end

local function fetch(id)
  return vim.json.decode(linear({ 'issue', 'view', id, '--json', '--no-download', '--no-pager' }))
end

local function read(path)
  local f = io.open(path, 'rb')
  if not f then
    return nil
  end
  local text = f:read('*a')
  f:close()
  return text
end

local function write(path, text)
  local f = assert(io.open(path, 'wb'))
  f:write(text)
  f:close()
end

-- Linear keeps no final newline; the file gets one.
local function lines(text)
  return vim.split((text or ''):gsub('\n$', ''), '\n', { plain = true })
end

local function buffer_text(buf)
  return table.concat(vim.api.nvim_buf_get_lines(buf, 0, -1, false), '\n')
end

-- Where a comment's quote is: the first line holding it, as written or with its markup.
local function locate(buf_lines, quote)
  local first = vim.split(quote, '\n', { plain = true })[1]
  for i, line in ipairs(buf_lines) do
    local col = line:find(first, 1, true)
    if col then
      return i - 1, col - 1, col - 1 + #first
    end
  end
  local bare = first:gsub('[%*`_]', '')
  for i, line in ipairs(buf_lines) do
    local col = line:gsub('[%*`_]', ''):find(bare, 1, true)
    if col then
      return i - 1, 0, #line
    end
  end
  return 0, 0, 0
end

-- Unresolved review threads, as diagnostics on the text they quote and cards in the pane.
local function show_comments(buf, issue)
  local threads, replies = {}, {}
  local function value(v)
    return v ~= vim.NIL and v or nil
  end
  for _, c in ipairs(issue.comments or {}) do
    local parent = value(c.parent)
    parent = type(parent) == 'table' and parent.id or parent
    c.resolvedAt, c.quotedText = value(c.resolvedAt), value(c.quotedText)
    if parent then
      replies[parent] = replies[parent] or {}
      table.insert(replies[parent], c)
    elseif not c.resolvedAt then
      table.insert(threads, c)
    end
  end
  local buf_lines = vim.api.nvim_buf_get_lines(buf, 0, -1, false)
  local diagnostics, cards = {}, {}
  for _, c in ipairs(threads) do
    local thread = { c }
    vim.list_extend(thread, replies[c.id] or {})
    local text = {}
    for _, t in ipairs(thread) do
      local who = (t.user and (t.user.displayName or t.user.name)) or 'someone'
      table.insert(text, who .. ': ' .. vim.trim(t.body))
    end
    local lnum, col, end_col = 0, 0, 0
    if c.quotedText then
      lnum, col, end_col = locate(buf_lines, c.quotedText)
    end
    table.insert(diagnostics, {
      lnum = lnum,
      col = col,
      end_col = end_col,
      severity = vim.diagnostic.severity.INFO,
      source = 'linear',
      message = table.concat(text, '\n\n'),
    })
    table.insert(cards, { line = lnum, quote = c.quotedText, thread = text, url = c.url })
  end
  vim.diagnostic.set(ns, buf, diagnostics)
  vim.b[buf].mdpane_comments = cards
end

-- Linear's uploads need the API key; the pane fetches them through nvim.
local function authorize_uploads()
  local mdpane = require('mdpane')
  if mdpane.headers['uploads.linear.app'] then
    return
  end
  local ok, token = pcall(linear, { 'auth', 'token' })
  if ok then
    mdpane.headers['uploads.linear.app'] = 'Authorization: ' .. vim.trim(token)
  end
end

local function attach(buf, issue)
  authorize_uploads()
  vim.b[buf].spec = { id = issue.identifier, url = issue.url }
  vim.b[buf].mdpane_heading = { title = issue.title, id = issue.identifier, state = issue.state and issue.state.name }
  -- The sections every spec has (write-spec's references/spec.md).
  vim.b[buf].mdpane_sections = {
    'Motivation',
    'Out of scope',
    'Solution',
    'Detailed design',
    'Compatibility and security',
    'Risks and mitigations',
  }
  show_comments(buf, issue)
end

function M.open(id)
  vim.fn.mkdir(dir, 'p')
  local ok, issue = pcall(fetch, id)
  if not ok then
    return vim.notify('spec: ' .. issue, vim.log.levels.ERROR)
  end
  local path = ('%s/%s.md'):format(dir, issue.identifier)
  local base_path = path .. '.base'
  local local_text, base = read(path), read(base_path)
  local remote = issue.description or ''
  if local_text and base and local_text:gsub('\n$', '') ~= base then
    -- Unpushed edits: keep them, merge Linear's changes in on push.
    vim.notify(('spec: %s has unpushed edits, kept'):format(issue.identifier))
  else
    write(path, remote .. '\n')
    write(base_path, remote)
  end
  vim.cmd.edit(vim.fn.fnameescape(path))
  attach(vim.api.nvim_get_current_buf(), issue)
  local mdpane = require('mdpane')
  if vim.env.ZELLIJ and not mdpane.is_open() then
    mdpane.open()
  end
end

-- Three-way merge of Linear's changes into the buffer. Returns whether it had conflicts.
local function merge(buf, base, remote)
  local tmp = vim.fn.tempname()
  local mine, old, theirs = tmp .. '.mine', tmp .. '.base', tmp .. '.linear'
  write(mine, buffer_text(buf) .. '\n')
  write(old, base .. '\n')
  write(theirs, remote .. '\n')
  local res = vim.system({ 'git', 'merge-file', '-p', '-L', 'yours', '-L', 'pulled', '-L', 'Linear', mine, old, theirs }, { text = true }):wait()
  vim.api.nvim_buf_set_lines(buf, 0, -1, false, lines(res.stdout))
  for _, f in ipairs({ mine, old, theirs }) do
    os.remove(f)
  end
  return res.code ~= 0
end

function M.push()
  local buf = vim.api.nvim_get_current_buf()
  local spec = vim.b[buf].spec
  if not spec then
    return vim.notify('spec: not a spec buffer', vim.log.levels.ERROR)
  end
  local path = vim.api.nvim_buf_get_name(buf)
  local base = read(path .. '.base') or ''
  local ok, issue = pcall(fetch, spec.id)
  if not ok then
    return vim.notify('spec: ' .. issue, vim.log.levels.ERROR)
  end
  local remote = issue.description or ''
  if remote ~= base then
    local conflicts = merge(buf, base, remote)
    write(path .. '.base', remote)
    attach(buf, issue)
    return vim.notify(
      conflicts and 'spec: Linear changed it too; resolve the conflict markers, then push again'
        or 'spec: merged the changes made in Linear; review, then push again',
      vim.log.levels.WARN
    )
  end
  local text = buffer_text(buf)
  if text == remote then
    return vim.notify('spec: nothing to push')
  end
  vim.cmd('silent write')
  local pushed, err = pcall(linear, { 'issue', 'update', spec.id, '--description-file', path })
  if not pushed then
    return vim.notify('spec: ' .. err, vim.log.levels.ERROR)
  end
  -- Linear rewrites the markdown it stores (bullets, table rules): continue from its version.
  issue = fetch(spec.id)
  write(path .. '.base', issue.description or '')
  if issue.description ~= text then
    local view = vim.fn.winsaveview()
    vim.api.nvim_buf_set_lines(buf, 0, -1, false, lines(issue.description))
    vim.fn.winrestview(view)
    vim.cmd('silent write')
  end
  attach(buf, issue)
  vim.notify('spec: pushed ' .. spec.id)
end

-- Pulls Linear's version and its comments again, merging into unpushed edits.
function M.pull()
  local buf = vim.api.nvim_get_current_buf()
  local spec = vim.b[buf].spec
  if not spec then
    return vim.notify('spec: not a spec buffer', vim.log.levels.ERROR)
  end
  local path = vim.api.nvim_buf_get_name(buf)
  local base = read(path .. '.base') or ''
  local issue = fetch(spec.id)
  local remote = issue.description or ''
  if remote ~= base then
    local conflicts = merge(buf, base, remote)
    write(path .. '.base', remote)
    if conflicts then
      vim.notify('spec: conflicts with Linear; resolve the markers', vim.log.levels.WARN)
    end
  end
  attach(buf, issue)
end

-- The issue in Linear's own editor, in a pane: its WYSIWYG and the review threads in place.
function M.web()
  local spec = vim.b.spec
  if not spec then
    return vim.notify('spec: not a spec buffer', vim.log.levels.ERROR)
  end
  vim.system({ 'zellij', 'run', '--direction', 'right', '--name', spec.id, '--close-on-exit', '--', 'guipane', 'mdpane', spec.url })
end

function M.setup()
  vim.diagnostic.config({ virtual_text = { prefix = '󰆉' }, signs = true }, ns)
  vim.api.nvim_create_user_command('Spec', function(opts)
    M.open(opts.args)
  end, { nargs = 1, desc = 'Edit the spec of a Linear issue' })
  vim.api.nvim_create_user_command('SpecPush', M.push, { desc = 'Send the spec to Linear' })
  vim.api.nvim_create_user_command('SpecPull', M.pull, { desc = 'Pull the spec and its comments from Linear' })
  vim.api.nvim_create_user_command('SpecWeb', M.web, { desc = "Open the spec's issue in Linear, in a pane" })
  vim.api.nvim_create_user_command('Specs', require('spec.picker').pick, { desc = 'Open a spec' })
  vim.keymap.set('n', '<leader>fd', require('spec.picker').pick, { desc = 'Find spec desks' })
end

return M
