vim.pack.add({
  'https://github.com/brianhuster/live-preview.nvim',
  'https://github.com/MeanderingProgrammer/render-markdown.nvim',
})

-- The plugin silently ignores EADDRINUSE, so a second nvim on the default port
-- would open the browser on the first instance's server. Use a free port per nvim.
local function free_port()
  local tcp = assert(vim.uv.new_tcp())
  tcp:bind('127.0.0.1', 0)
  local port = tcp:getsockname().port
  tcp:close()
  return port
end

-- Rendered in every mode, revealed only where the cursor is (lua/md_reveal.lua). Nothing adds or
-- removes a line as the cursor moves: fences become a bar on their own line, headings get no border
-- line. Tables are aligned by padding their cells.
require('render-markdown').setup({
  completions = { lsp = { enabled = true } },
  render_modes = true,
  anti_conceal = {
    enabled = true,
    ignore = {
      code_background = true,
      head_background = true,
      indent = true,
      sign = true,
      table_border = true,
      virtual_lines = true,
    },
  },
  heading = { border = false, sign = false },
  -- The padding takes the backticks' place, so revealing them shifts nothing.
  -- Mermaid blocks show their diagram instead (snacks.nvim image), with no block background around it.
  code = { border = 'thin', sign = false, inline_pad = 1, disable = { 'mermaid' } },
  pipe_table = { style = 'full', cell = 'padded' },
  -- `- [ ] ` rendered at its own width: the box where `[` is, the text where it starts raw.
  checkbox = { left_pad = 2, right_pad = 2 },
})

require('md_reveal').setup()

-- json's highlights query conceals the quotes, hidden in fenced json blocks by markdown's
-- conceallevel; they get the string colour instead.
do
  local text = {}
  for _, file in ipairs(vim.treesitter.query.get_files('json', 'highlights')) do
    text[#text + 1] = table.concat(vim.fn.readfile(file), '\n')
  end
  local query = table.concat(text, '\n'):gsub('%(#set! conceal .-%)', ''):gsub('@conceal', '@string')
  vim.treesitter.query.set('json', 'highlights', query)
end

vim.api.nvim_create_autocmd('FileType', {
  pattern = 'markdown',
  callback = function(args)
    require('md_lists').attach(args.buf)
    -- No language server answers hover in markdown, so K is free.
    for _, lhs in ipairs({ 'K', '<leader>v' }) do
      vim.keymap.set('n', lhs, require('md_zoom').open, { buffer = args.buf, desc = 'View diagram fullscreen' })
    end
    vim.opt_local.wrap = true
    vim.opt_local.linebreak = true
    vim.opt_local.breakindent = true
  end,
})

vim.keymap.set('n', '<leader>ur', '<CMD>RenderMarkdown toggle<CR>', { desc = 'RenderMarkdown toggle' })

require('livepreview.config').set({
  -- Serve from the file's directory so relative images/links resolve.
  dynamic_root = true,
  port = free_port(),
})

vim.keymap.set('n', '<leader>up', function()
  vim.cmd('LivePreview start')
end, { desc = 'Markdown Preview (browser)' })

vim.keymap.set('n', '<leader>uP', function()
  vim.cmd('LivePreview close')
end, { desc = 'Close Markdown Preview' })

require('spec').setup()
require('md_nav').setup()
require('md_diagrams').setup()
require('md_linear').setup()
