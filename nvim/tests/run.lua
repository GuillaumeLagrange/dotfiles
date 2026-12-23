-- nvim --headless -u NONE -l nvim/tests/run.lua: runs every *_test.lua beside it.
local here = vim.fn.fnamemodify(debug.getinfo(1, 'S').source:sub(2), ':p:h')
package.path = here .. '/../lua/?.lua;' .. here .. '/?.lua;' .. package.path

local failed, ran = 0, 0
function _G.test(name, run)
  ran = ran + 1
  local ok, err = xpcall(run, debug.traceback)
  if not ok then
    failed = failed + 1
    io.stdout:write('FAIL ', name, '\n', err, '\n')
  end
end

function _G.eq(want, got, what)
  if not vim.deep_equal(want, got) then
    error(('%s\nwant %s\ngot  %s'):format(what or 'not equal', vim.inspect(want), vim.inspect(got)), 2)
  end
end

for _, file in ipairs(vim.fn.glob(here .. '/*_test.lua', true, true)) do
  dofile(file)
end
io.stdout:write(('%d tests, %d failed\n'):format(ran, failed))
os.exit(failed == 0 and 0 or 1)
