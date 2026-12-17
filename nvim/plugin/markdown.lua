vim.pack.add({
  'https://github.com/MeanderingProgrammer/render-markdown.nvim',
})

-- Rendered in every mode but insert, where the cursor line shows its markup: moving around
-- never changes what is on screen, only starting to type in a line does. Nothing adds virtual
-- lines or pads table cells, which would reflow the lines below.
require('render-markdown').setup({
  completions = { lsp = { enabled = true } },
  render_modes = { 'n', 'c', 'i', 'v', 'V', '\22' },
  anti_conceal = {
    enabled = true,
    disabled_modes = { 'n', 'c', 'v', 'V', '\22' },
    ignore = { code_background = true, indent = true, sign = true, table_border = true },
  },
  win_options = { concealcursor = { rendered = 'nvc' } },
  heading = { border = false, sign = false },
  code = { border = 'thin', sign = false },
  pipe_table = { style = 'normal', cell = 'overlay' },
})

vim.api.nvim_create_autocmd('FileType', {
  pattern = 'markdown',
  callback = function()
    vim.opt_local.wrap = true
    vim.opt_local.linebreak = true
    vim.opt_local.breakindent = true
  end,
})

vim.keymap.set('n', '<leader>ur', '<CMD>RenderMarkdown toggle<CR>', { desc = 'RenderMarkdown toggle' })
vim.keymap.set('n', '<leader>up', function()
  require('mdpane').toggle()
end, { desc = 'Markdown preview pane' })

require('spec').setup()
