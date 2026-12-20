-- Picker over the spec folders of every work session (`<session>/specs/<slug>/`), listed by title
-- with their open decisions (`## ❓`) and hard parts (`## ⚠️`) from desk.md. Opening one edits its
-- desk and loads its spec and notes as buffers.

local M = {}

local SPEC_GLOB = vim.fn.expand('~/codspeed/sessions') .. '/*/specs/*/spec.md'
local FILES = { 'desk.md', 'spec.md', 'notes.md' }

local function read_lines(path)
  local ok, lines = pcall(vim.fn.readfile, path)
  return ok and lines or {}
end

-- `key: value` lines of the front matter.
local function front_matter(lines)
  local fields = {}
  if lines[1] ~= '---' then
    return fields
  end
  for index = 2, #lines do
    if lines[index] == '---' then
      break
    end
    local key, value = lines[index]:match('^(%w+):%s*(.-)%s*$')
    if key then
      fields[key] = value
    end
  end
  return fields
end

local function load(spec_path)
  local dir = vim.fs.dirname(spec_path)
  local fields = front_matter(read_lines(spec_path))
  local open, hard, modified = 0, 0, 0
  for _, line in ipairs(read_lines(dir .. '/desk.md')) do
    if line:find('^## ❓') then
      open = open + 1
    elseif line:find('^## ⚠') then
      hard = hard + 1
    end
  end
  for _, name in ipairs(FILES) do
    local stat = vim.uv.fs_stat(dir .. '/' .. name)
    modified = math.max(modified, stat and stat.mtime.sec or 0)
  end
  local title = fields.title or vim.fs.basename(dir)
  local session = dir:match('/sessions/([^/]+)/specs/')
  return {
    text = table.concat({ title, session, fields.issue or '' }, ' '),
    file = dir .. '/desk.md',
    dir = dir,
    title = title,
    session = session,
    issue = fields.issue,
    open = open,
    hard = hard,
    modified = modified,
  }
end

local function open_spec(picker, item, name)
  picker:close()
  if not item then
    return
  end
  for _, file in ipairs(FILES) do
    vim.cmd.badd(vim.fn.fnameescape(item.dir .. '/' .. file))
  end
  vim.cmd.edit(vim.fn.fnameescape(item.dir .. '/' .. name))
end

function M.pick()
  local items = vim.tbl_map(load, vim.fn.glob(SPEC_GLOB, false, true))
  table.sort(items, function(left, right)
    return left.modified > right.modified
  end)
  Snacks.picker({
    title = 'Specs',
    items = items,
    matcher = { sort_empty = false },
    format = function(item)
      return {
        { item.open > 0 and ('❓%d '):format(item.open) or '   ', 'DiagnosticWarn' },
        { item.hard > 0 and ('⚠️%d '):format(item.hard) or '    ', 'DiagnosticError' },
        { item.title, 'Normal' },
        { '  ' .. item.session, 'Comment' },
        { item.issue and ('  ' .. item.issue) or '', 'Special' },
      }
    end,
    confirm = function(picker, item)
      open_spec(picker, item, 'desk.md')
    end,
    actions = {
      open_spec_file = function(picker, item)
        open_spec(picker, item, 'spec.md')
      end,
      open_notes = function(picker, item)
        open_spec(picker, item, 'notes.md')
      end,
    },
    win = {
      input = {
        keys = {
          ['<c-e>'] = { 'open_spec_file', mode = { 'n', 'i' }, desc = 'Open spec.md' },
          ['<c-o>'] = { 'open_notes', mode = { 'n', 'i' }, desc = 'Open notes.md' },
        },
      },
    },
  })
end

return M
