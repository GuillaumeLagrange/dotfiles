vim.pack.add({
  'https://github.com/folke/snacks.nvim',
})

-- Device pixels per CSS pixel of mermaid renders.
local MERMAID_SCALE = '3'

---@type snacks.Config
require('snacks').setup({
  bigfile = {
    notify = true, -- show notification when big file detected
    size = 1.5 * 1024 * 1024, -- 1.5MB
    line_length = 1000, -- average line length (useful for minified files)
    -- Enable or disable features when big file detected
    ---@param ctx {buf: number, ft:string}
    setup = function(ctx)
      local buf = ctx.buf
      if vim.fn.exists(':NoMatchParen') ~= 0 then
        vim.cmd([[NoMatchParen]])
      end

      -- Shadow matchit's global `%` with the builtin `%`
      local opts = { buffer = buf, silent = true, remap = false }
      for _, mode in ipairs({ 'n', 'x', 'o' }) do
        vim.keymap.set(mode, '%', '%', opts)
        vim.keymap.set(mode, 'g%', '%', opts)
      end
      vim.b[buf].large_file = true
      for _, win in ipairs(vim.fn.win_findbuf(buf)) do
        vim.wo[win].breakindent = false
      end

      Snacks.util.wo(0, { foldmethod = 'manual', statuscolumn = '', conceallevel = 0 })
      vim.b.completion = false
      vim.b.minianimate_disable = true
      vim.b.minihipatterns_disable = true
      vim.schedule(function()
        if vim.api.nvim_buf_is_valid(ctx.buf) then
          vim.bo[ctx.buf].syntax = ctx.ft
        end
      end)
    end,
  },
  dashboard = { enabled = false },
  explorer = {
    enabled = true,
    replace_netrw = true,
  },
  image = {
    enabled = true,
    doc = {
      inline = true,
      float = true,
      max_width = 120,
      max_height = 50,
      -- A diagram replaces its source, shown again while the cursor is in it.
      conceal = function(_, type)
        return type == 'math' or type == 'chart'
      end,
    },
    resolve = function(_, src)
      return require('linear_uploads').resolve(src)
    end,
    convert = {
      mermaid = function()
        local theme = vim.o.background == 'light' and 'neutral' or 'dark'
        return { '-i', '{src}', '-o', '{file}', '-b', 'transparent', '-t', theme, '-s', MERMAID_SCALE }
      end,
    },
  },
  input = { enabled = true },
  picker = {
    enabled = true,
    formatters = {
      file = {
        filename_first = false,
        truncate = 80,
        filename_only = false,
        icon_width = 2,
        git_status_hl = true,
      },
    },
  },
  quickfile = { enabled = true },
  styles = {
    notification = {
      wo = { wrap = true },
    },
  },
})

-- mmdc writes its PNG at 72 DPI whatever the scale, and snacks sizes an image by its DPI. Stamping
-- the scale into the DPI keeps the diagram's size while the terminal downsamples the extra pixels.
-- snacks reads the DPI in the file's own unit, per centimeter for a PNG: identify reports it per inch.
do
  local function upvalue(fn, name)
    for index = 1, math.huge do
      local upvalue_name, value = debug.getupvalue(fn, index)
      if upvalue_name == nil or upvalue_name == name then
        return value
      end
    end
  end
  local Convert = upvalue(require('snacks.image.convert').convert, 'Convert')
  local commands = Convert and upvalue(Convert._resolve, 'commands')
  if commands and commands.mmd and commands.identify then
    for _, identify in ipairs(commands.identify.cmd) do
      for index, arg in ipairs(identify.args) do
        if arg == '-format' then
          table.insert(identify.args, index, '-units')
          table.insert(identify.args, index + 1, 'PixelsPerInch')
          break
        end
      end
    end
    -- snacks also calls on_done for a step whose file is already cached; only a fresh render needs it.
    commands.mmd.on_done = function(step)
      if not step.proc then
        return
      end
      local density = tostring(72 * tonumber(MERMAID_SCALE))
      vim.system({ 'magick', step.file, '-units', 'PixelsPerInch', '-density', density, step.file }):wait()
    end
  else
    vim.notify('snacks.image changed: mermaid diagrams render at low resolution', vim.log.levels.WARN)
  end

  -- snacks fits an image to the window's full width, sign and number columns included, which
  -- pushes its right edge out of the window.
  local Placement = require('snacks.image.placement')
  local state = Placement.state
  function Placement:state()
    if self.configured_max_width == nil then
      self.configured_max_width = self.opts.max_width or false
    end
    local max_width = self.configured_max_width or math.huge
    for _, win in ipairs(self:wins()) do
      local info = vim.fn.getwininfo(win)[1]
      max_width = math.min(max_width, info.width - info.textoff)
    end
    self.opts.max_width = max_width ~= math.huge and max_width or nil
    return state(self)
  end
end

-- zellij draws kitty graphics since 0.45, which snacks predates. Unicode placeholders (inline
-- images) need the patched zellij of pkgs/zellij, which a session started before it lacks: a kitty
-- query with `U=1` answers OK only there. Without them snacks shows images in a float. The answer
-- comes before the one to snacks' own detection query, sent later, so before any image is drawn.
if vim.env.ZELLIJ then
  local zellij_env
  for _, env in ipairs(Snacks.image.terminal.envs()) do
    if env.name == 'zellij' then
      zellij_env = env
    end
  end
  zellij_env.supported = true
  zellij_env.placeholders = false
  local PROBE_ID = 'i=31'
  vim.api.nvim_create_autocmd('TermResponse', {
    group = vim.api.nvim_create_augroup('snacks_zellij_placeholders', { clear = true }),
    callback = function(ev)
      local reply = ev.data.sequence:match('_G' .. PROBE_ID .. ';([^\27]*)')
      if not reply then
        return
      end
      zellij_env.placeholders = reply == 'OK'
      Snacks.image.terminal._env = nil
      return true
    end,
  })
  local function probe()
    vim.api.nvim_ui_send('\27_G' .. PROBE_ID .. ',a=q,U=1,s=1,v=1,f=24;AAAA\27\\')
  end
  if #vim.api.nvim_list_uis() > 0 then
    probe()
  else
    vim.api.nvim_create_autocmd('UIEnter', { once = true, callback = probe })
  end
end

-- Top Pickers & Explorer
vim.keymap.set('n', '<leader><space>', function()
  Snacks.picker.smart({ filter = { cwd = true } })
end, { desc = 'Smart Find Files' })
vim.keymap.set('n', '<leader>,', function()
  Snacks.picker.buffers()
end, { desc = 'Buffers' })
vim.keymap.set('n', '<leader>/', function()
  Snacks.picker.grep()
end, { desc = 'Grep' })
vim.keymap.set('n', '<leader>:', function()
  Snacks.picker.command_history()
end, { desc = 'Command History' })
vim.keymap.set('n', '<leader>n', function()
  Snacks.notifier.show_history()
end, { desc = 'Notification History' })
vim.keymap.set('n', '<leader>e', function()
  Snacks.explorer()
end, { desc = 'File Explorer' })

-- find
vim.keymap.set('n', '<leader>fb', function()
  Snacks.picker.buffers()
end, { desc = 'Buffers' })
vim.keymap.set('n', '<leader>fc', function()
  Snacks.picker.files({ cwd = vim.fn.stdpath('config') })
end, { desc = 'Find Config File' })
vim.keymap.set('n', '<leader>ff', function()
  Snacks.picker.files()
end, { desc = 'Find Files' })
vim.keymap.set('n', '<leader>fg', function()
  Snacks.picker.git_files()
end, { desc = 'Find Git Files' })
vim.keymap.set('n', '<leader>fs', function()
  Snacks.picker.git_status()
end, { desc = 'Git Status Files' })
vim.keymap.set('n', '<leader>fr', function()
  Snacks.picker.recent()
end, { desc = 'Recent' })
vim.keymap.set('n', '<leader>fw', function()
  Snacks.picker.files({ cwd = '.github' })
end, { desc = 'Find Workflow Files' })
vim.keymap.set('n', '<leader>fp', function()
  Snacks.picker.files({ cwd = '~/.claude/plans' })
end, { desc = 'Find Plans' })

-- Grep
vim.keymap.set('n', '<leader>sb', function()
  Snacks.picker.lines()
end, { desc = 'Buffer Lines' })
vim.keymap.set('n', '<leader>sB', function()
  Snacks.picker.grep_buffers()
end, { desc = 'Grep Open Buffers' })
vim.keymap.set('n', '<leader>sg', function()
  Snacks.picker.grep()
end, { desc = 'Grep' })
vim.keymap.set({ 'n', 'x' }, '<leader>sw', function()
  Snacks.picker.grep_word()
end, { desc = 'Visual selection or word' })

-- search
vim.keymap.set('n', '<leader>s"', function()
  Snacks.picker.registers()
end, { desc = 'Registers' })
vim.keymap.set('n', '<leader>s/', function()
  Snacks.picker.search_history()
end, { desc = 'Search History' })
vim.keymap.set('n', '<leader>sa', function()
  Snacks.picker.autocmds()
end, { desc = 'Autocmds' })
vim.keymap.set('n', '<leader>sc', function()
  Snacks.picker.command_history()
end, { desc = 'Command History' })
vim.keymap.set('n', '<leader>sC', function()
  Snacks.picker.commands()
end, { desc = 'Commands' })
vim.keymap.set('n', '<leader>sd', function()
  Snacks.picker.diagnostics()
end, { desc = 'Diagnostics' })
vim.keymap.set('n', '<leader>sD', function()
  Snacks.picker.diagnostics_buffer()
end, { desc = 'Buffer Diagnostics' })
vim.keymap.set('n', '<leader>sh', function()
  Snacks.picker.help()
end, { desc = 'Help Pages' })
vim.keymap.set('n', '<leader>sH', function()
  Snacks.picker.highlights()
end, { desc = 'Highlights' })
vim.keymap.set('n', '<leader>si', function()
  Snacks.picker.icons()
end, { desc = 'Icons' })
vim.keymap.set('n', '<leader>sj', function()
  Snacks.picker.jumps()
end, { desc = 'Jumps' })
vim.keymap.set('n', '<leader>sk', function()
  Snacks.picker.keymaps()
end, { desc = 'Keymaps' })
vim.keymap.set('n', '<leader>sl', function()
  Snacks.picker.loclist()
end, { desc = 'Location List' })
vim.keymap.set('n', '<leader>sm', function()
  Snacks.picker.marks()
end, { desc = 'Marks' })
vim.keymap.set('n', '<leader>sM', function()
  Snacks.picker.man()
end, { desc = 'Man Pages' })
vim.keymap.set('n', '<leader>sq', function()
  Snacks.picker.qflist()
end, { desc = 'Quickfix List' })

-- LSP
vim.keymap.set('n', 'gd', function()
  Snacks.picker.lsp_definitions()
end, { desc = 'Goto Definition' })
vim.keymap.set('n', 'gD', function()
  Snacks.picker.lsp_declarations()
end, { desc = 'Goto Declaration' })
vim.keymap.set('n', 'grr', function()
  Snacks.picker.lsp_references()
end, { desc = 'References' })
vim.keymap.set('n', 'gri', function()
  Snacks.picker.lsp_implementations()
end, { desc = 'Goto Implementation' })
vim.keymap.set('n', 'grt', function()
  Snacks.picker.lsp_type_definitions()
end, { desc = 'Goto Type Definition' })
vim.keymap.set('n', '<leader>ss', function()
  Snacks.picker.lsp_symbols()
end, { desc = 'LSP Symbols' })
vim.keymap.set('n', '<leader>sS', function()
  Snacks.picker.lsp_workspace_symbols()
end, { desc = 'LSP Workspace Symbols' })

-- Other
vim.keymap.set('n', '<leader>z', function()
  Snacks.zen()
end, { desc = 'Toggle Zen Mode' })
vim.keymap.set('n', '<leader>Z', function()
  Snacks.zen.zoom()
end, { desc = 'Toggle Zoom' })
vim.keymap.set({ 'n', 't' }, [[<c-\>]], function()
  Snacks.terminal()
end, { desc = 'Toggle Terminal' })
