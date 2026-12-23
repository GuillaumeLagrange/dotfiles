-- Drives the preview through real buffers against a surface that keeps the document as Tern does.

local shown -- the last surface opened

local function fake_surface(opts)
  local surface = {
    nodes = {},
    frames = 0,
    reveals = {},
    opts = opts,
    styles = {},
    buf = vim.api.nvim_create_buf(false, true),
    float = opts.win,
    cell_w = 10,
    cell_h = 17,
  }
  local function index(node, parent)
    assert(not surface.nodes[node.id], 'duplicate id ' .. node.id)
    surface.nodes[node.id] = node
    node.parent, node.p, node.c = parent, node.p or {}, node.c or {}
    for _, child in ipairs(node.c) do
      index(child, node)
    end
  end
  local function forget(node)
    surface.nodes[node.id] = nil
    for _, child in ipairs(node.c) do
      forget(child)
    end
  end
  local function get(id)
    return assert(surface.nodes[id], 'unknown id ' .. tostring(id))
  end
  index({ id = 'md' })
  local ops = {
    add = function(id, parent, before, node)
      eq(id, node.id)
      local into = get(parent)
      local at = #into.c + 1
      if before ~= vim.NIL then
        at = nil
        for i, child in ipairs(into.c) do
          at = child.id == before and i or at
        end
        assert(at, 'no sibling ' .. tostring(before) .. ' in ' .. parent)
      end
      table.insert(into.c, at, node)
      index(node, into)
    end,
    del = function(id)
      local node = get(id)
      node.parent.c = vim.tbl_filter(function(child)
        return child ~= node
      end, node.parent.c)
      forget(node)
    end,
    set = function(id, props)
      for key, value in pairs(props) do
        if value == vim.NIL then
          value = nil
        end
        get(id).p[key] = value
      end
    end,
    text = function(id, how, text)
      eq('replace', how)
      get(id).p.text = text
    end,
    reveal = function(id)
      get(id)
      table.insert(surface.reveals, id)
    end,
  }
  function surface:send(verb, body)
    if verb == 'f' then
      self.frames = self.frames + 1
      self.last = body
      -- As the wire carries it.
      for _, op in ipairs(vim.json.decode(vim.json.encode(body.ops))) do
        ops[op[1]](unpack(op, 2))
      end
      if not self.silent then
        opts.on_event({ ev = 'ack', s = body.s })
      end
    end
  end
  function surface:style(name, css)
    self.styles[name] = css
  end
  function surface:expand(full)
    self.full = full
  end
  function surface:close()
    if not self.closed then
      self.closed = true
      opts.on_close()
    end
  end
  shown = surface
  return surface
end
package.loaded.surface = { open = fake_surface }
local mdview = require('mdview')

-- What the preview draws, ids and view state aside.
local function drawing(node)
  node = node or shown.nodes.main
  return {
    k = node.k,
    role = node.p.role,
    text = node.p.text,
    c = vim.tbl_map(drawing, node.c),
  }
end

local function settle()
  local done = false
  vim.schedule(function()
    vim.schedule(function()
      done = true
    end)
  end)
  vim.wait(1000, function()
    return done
  end, 1)
end

local function open(lines)
  if shown then
    shown:close()
  end
  vim.cmd('silent! only! | enew!')
  vim.api.nvim_buf_set_lines(0, 0, -1, false, lines)
  mdview.toggle()
  return vim.api.nvim_get_current_buf()
end

local function cursor(line)
  vim.api.nvim_win_set_cursor(0, { line, 0 })
  vim.api.nvim_exec_autocmds('CursorMoved', { buffer = 0 })
end

local function edit(first, last, lines)
  vim.api.nvim_buf_set_lines(0, first, last, false, lines)
  settle()
end

local function click(id, before)
  shown.opts.on_event({ ev = 'action', id = id, act = 'goto', before = before })
  settle()
end

-- Goes to the page, as a window.
local function enter_page(line, col)
  vim.api.nvim_set_current_win(shown.opts.win)
  vim.api.nvim_win_set_cursor(0, { line, col or 0 })
  vim.api.nvim_exec_autocmds('CursorMoved', { buffer = 0 })
end

-- The source shown with its caret in brackets, and what is selected in braces.
local function raw()
  local out = {}
  for _, part in ipairs((shown.nodes.raw or { c = {} }).c) do
    local class, text = part.p.class, part.p.text
    out[#out + 1] = (class == 'caret' or class == 'bar') and '[' .. text .. ']' or class == 'picked' and '{' .. text .. '}' or text
  end
  return table.concat(out)
end

local SPEC = {
  '---', -- 1
  'title: A title: with a colon',
  'issue: COD-1',
  '---',
  '',
  '* one', -- 6
  '* two',
  '  continued',
  '',
  '>>> ## Hidden', -- 10
  '',
  'inside', -- 12
  '',
  '```sh',
  '>>>', -- 15, not the end: in a fence
  '```',
  '',
  '>>>', -- 18
  '',
  '## Heading', -- 20
  '',
  '```mermaid',
  'graph LR',
  '',
  'a --> b',
  '```',
  '',
  'last', -- 28
}

local function texts(node)
  return vim.tbl_map(function(child)
    return child.p.text or child.k
  end, node.c)
end

test('a document becomes a header, one node per block and folds', function()
  open(SPEC)
  local main = shown.nodes.main
  eq({
    'col',
    '* one',
    '* two\n  continued',
    'section',
    '## Heading',
    '```mermaid\ngraph LR\n\na --> b\n```',
    'last',
    'col',
  }, texts(main))
  eq({ 'A title: with a colon', 'COD-1' }, texts(main.c[1]))
  eq({ '## Hidden', 'inside', '```sh\n>>>\n```' }, texts(main.c[4]))
  eq('page.end', main.c[#main.c].p.role)
end)

test('an edit sends its block alone and keeps the others', function()
  open(SPEC)
  local before = vim.tbl_keys(shown.nodes)
  edit(5, 6, { '* one, edited' })
  eq({ { 'text', shown.nodes.main.c[2].id, 'replace', '* one, edited' } }, shown.last.ops)
  table.sort(before)
  local after = vim.tbl_keys(shown.nodes)
  table.sort(after)
  eq(before, after)
end)

test('edits inside a fold do not close it', function()
  open(SPEC)
  cursor(12)
  local fold = shown.nodes.main.c[4]
  eq(false, fold.p.collapsed)
  edit(11, 12, { 'inside, edited', '', 'and more' })
  eq({ '## Hidden', 'inside, edited', 'and more', '```sh\n>>>\n```' }, texts(fold))
  eq(false, fold.p.collapsed)
end)

test('after any edits the preview is the one a fresh open draws', function()
  math.randomseed(1)
  local pieces = {
    { '' },
    { 'text' },
    { '* item' },
    { '1. first', '2. second' },
    { '## Title' },
    { '>>> Fold', 'body', '>>>' },
    { '>>> Open fold' },
    { '>>>' },
    { '```lua', 'x()', '```' },
    { '```' },
    { '| a | b |', '| - | - |', '| 1 | 2 |' },
    { '---' },
    { '---', 'title: T', '---' },
  }
  for round = 1, 30 do
    open(SPEC)
    -- Edits from the page also move its caret about.
    if round % 2 == 0 then
      vim.api.nvim_set_current_win(shown.opts.win)
    end
    for step = 1, 12 do
      local count = vim.api.nvim_buf_line_count(0)
      local first = math.random(0, count)
      local last = math.min(count, first + math.random(0, 4))
      local at_top = math.random(6) == 1
      edit(at_top and 0 or first, at_top and 0 or last, pieces[math.random(#pieces)])
      if step % 3 == 0 then
        cursor(math.random(1, vim.api.nvim_buf_line_count(0)))
      end
    end
    local source = vim.fn.win_getid(1)
    vim.api.nvim_set_current_win(source)
    vim.api.nvim_exec_autocmds('WinEnter', {})
    eq(nil, shown.nodes.raw, 'no caret once the page is left')
    for _, node in pairs(shown.nodes) do
      eq(nil, node.p.hidden, 'nothing stays hidden')
    end
    local updated = drawing()
    local lines = vim.api.nvim_buf_get_lines(0, 0, -1, false)
    open(lines)
    eq(drawing(), updated, 'differs for:\n' .. table.concat(lines, '\n'))
  end
end)

test('the cursor marks and reveals its block, opening the fold around it', function()
  open(SPEC)
  local main = shown.nodes.main
  cursor(20)
  eq('pick', main.c[5].p.mark)
  eq(main.c[5].id, shown.reveals[#shown.reveals])
  eq(true, main.c[4].p.collapsed)
  cursor(12)
  eq(nil, main.c[5].p.mark)
  eq('pick', main.c[4].c[2].p.mark)
  eq(false, main.c[4].p.collapsed)
  cursor(1)
  eq('head', shown.reveals[#shown.reveals])
  local frames = shown.frames
  cursor(2)
  eq(frames, shown.frames, 'a move within a block sends nothing')
end)

test('a click moves the cursor to the line its block is at now', function()
  open(SPEC)
  local heading = shown.nodes.main.c[5].id
  local inside = shown.nodes.main.c[4].c[2].id
  edit(4, 4, { 'a new paragraph', '' })
  click(heading)
  eq('## Heading', vim.api.nvim_get_current_line())
  click(inside)
  eq('inside', vim.api.nvim_get_current_line())
  eq(shown.opts.win, vim.api.nvim_get_current_win(), 'a click is where one types next')
end)

test('at most two frames wait for an answer, the rest join the next', function()
  open(SPEC)
  shown.silent = true
  local frames = shown.frames
  for i = 1, 5 do
    edit(27, 28, { 'last ' .. i })
  end
  eq(frames + 2, shown.frames)
  shown.opts.on_event({ ev = 'ack', s = shown.frames })
  eq(frames + 3, shown.frames)
  eq('last 5', shown.nodes.main.c[7].p.text)
end)

test('closing stops following the buffer, and opens again', function()
  open(SPEC)
  local first = shown
  mdview.toggle()
  eq(true, first.closed)
  local frames = first.frames
  edit(27, 28, { 'unseen' })
  eq(frames, first.frames)
  mdview.toggle()
  assert(shown ~= first)
  eq('unseen', shown.nodes.main.c[7].p.text)
end)

test('in the page, the block of the cursor shows its source and a caret', function()
  open(SPEC)
  local two = shown.nodes.main.c[3]
  enter_page(8, 4)
  eq('* two\n  co[n]tinued', raw())
  eq(true, two.p.hidden)
  eq('raw.caret', shown.reveals[#shown.reveals])
  enter_page(20, 3)
  eq('## [H]eading', raw())
  eq('raw h2', shown.nodes.raw.p.class)
  eq(nil, two.p.hidden)
  enter_page(2, 0)
  eq('---\n[t]itle: A title: with a colon\nissue: COD-1\n---', raw())
  eq(true, shown.nodes.head.p.hidden)
  enter_page(9)
  eq('[\u{a0}]', raw())
  eq(nil, shown.nodes.head.p.hidden)
end)

test('a picture stays drawn under its source', function()
  open(SPEC)
  local diagram = shown.nodes.main.c[6]
  enter_page(23)
  eq('```mermaid\n[g]raph LR\n\na --> b\n```', raw())
  eq(nil, diagram.p.hidden)
end)

test('a line in a fold is edited in the fold', function()
  open(SPEC)
  enter_page(12, 2)
  eq('in[s]ide', raw())
  eq(shown.nodes.main.c[4], shown.nodes.raw.parent)
  enter_page(10, 0)
  eq('[>]>> ## Hidden', raw())
  eq(shown.nodes.main, shown.nodes.raw.parent)
end)

test('what is selected shows', function()
  open(SPEC)
  enter_page(28, 0)
  vim.cmd('normal! vl')
  vim.api.nvim_exec_autocmds('CursorMoved', { buffer = 0 })
  eq('{l}[a]st', raw())
  vim.cmd('normal! \27')
end)

test('a character of several bytes is one under the caret', function()
  open({ 'né à' })
  enter_page(1, 1)
  eq('n[é] à', raw())
end)

test('a click in drawn text goes to its place in the source', function()
  open({ 'some **bold** and [a link](https://x.y/z.b) then `code` end', '', '| a | b |', '| - | - |', '| c | dd |' })
  local paragraph, tab = shown.nodes.main.c[1].id, shown.nodes.main.c[2].id
  local function at(id, before)
    click(id, before)
    local pos = vim.api.nvim_win_get_cursor(0)
    return pos[1] .. ':' .. vim.api.nvim_get_current_line():sub(pos[2] + 1)
  end
  eq('1:some **bold** and [a link](https://x.y/z.b) then `code` end', at(paragraph, ''))
  eq('1:ld** and [a link](https://x.y/z.b) then `code` end', at(paragraph, 'some bo'))
  eq('1:link](https://x.y/z.b) then `code` end', at(paragraph, 'some bold and a '))
  vim.cmd('wincmd p')
  eq('1:en `code` end', at(paragraph, 'some bold and a link th'))
  eq('5:d |', at(tab, 'abcd'))
end)

test('a click in the source goes to its character', function()
  open({ 'hello world', '', 'x' })
  enter_page(1, 0)
  click('raw', 'hello wo')
  eq({ 1, 8 }, vim.api.nvim_win_get_cursor(0))
end)

test('the windows on the buffer keep the same line', function()
  open(SPEC)
  cursor(20)
  eq(20, vim.api.nvim_win_get_cursor(shown.opts.win)[1])
  enter_page(12)
  eq(12, vim.api.nvim_win_get_cursor(vim.fn.win_getid(1))[1])
end)

test('in place, the page covers the window and is edited', function()
  open(SPEC)
  mdview.toggle()
  eq(1, #vim.api.nvim_list_wins())
  mdview.toggle_here()
  eq(1, #vim.api.nvim_list_wins())
  eq(vim.api.nvim_get_current_win(), shown.opts.win)
  cursor(20)
  eq('[#]# Heading', raw())
  local page = shown
  mdview.toggle_here()
  eq(true, page.closed)
  eq({ 20, 0 }, vim.api.nvim_win_get_cursor(0))
end)

test('another file in the window ends its page', function()
  open(SPEC)
  mdview.toggle()
  mdview.toggle_here()
  local page = shown
  vim.cmd('enew!')
  settle()
  eq(true, page.closed)
end)

test('a picture clicked covers the editor, and leaves as it was', function()
  open(SPEC)
  cursor(20)
  shown.opts.on_event({ ev = 'zoom', text = '```mermaid\nx\n```', rect = { 10, 20, 200, 100 } })
  shown.opts.on_event({ ev = 'action', id = shown.nodes.main.c[6].id, act = 'goto' })
  settle()
  eq(20, vim.api.nvim_win_get_cursor(0)[1], 'its block is not edited')
  eq(true, shown.full)
  eq('```mermaid\nx\n```', shown.nodes['zoom.md'].p.text)
  shown.opts.on_show()
  shown.opts.on_mouse('ScrollWheelUp', {})
  shown.opts.on_mouse('Mouse', { screencol = 5, screenrow = 5 })
  shown.opts.on_mouse('Drag', { screencol = 9, screenrow = 5 })
  shown.opts.on_mouse('Release', { screencol = 9, screenrow = 5 })
  eq(true, shown.full, 'a drag does not close it')
  shown.opts.on_mouse('Mouse', { screencol = 9, screenrow = 5 })
  shown.opts.on_mouse('Release', { screencol = 9, screenrow = 5 })
  vim.wait(2000, function()
    return not shown.full
  end, 5)
  shown.opts.on_show()
  eq(nil, shown.nodes.layer)
  cursor(28)
  eq('pick', shown.nodes.main.c[7].p.mark)
end)
