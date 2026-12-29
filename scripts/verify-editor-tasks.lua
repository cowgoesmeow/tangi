-- TANGI_PROOF_CLI=/absolute/tangi nvim --headless -u NONE -i NONE -l scripts/verify-editor-tasks.lua
local api = vim.api
vim.opt.runtimepath:prepend(vim.fn.getcwd() .. '/editors/neovim')
local root = vim.fn.tempname()
vim.fn.mkdir(root .. '/nested', 'p')
local function verify()
  assert(vim.env.TANGI_PROOF_CLI, 'TANGI_PROOF_CLI must point to the matching CLI')
  vim.g.tangi_lsp = false
  vim.g.tangi_executable = vim.env.TANGI_PROOF_CLI
  vim.fn.writefile({ '{}' }, root .. '/package.json')
  vim.fn.writefile({ '{}' }, root .. '/nested/tsconfig.json')
  local file = root .. '/nested/main.tg'
  vim.fn.writefile({ '// Unicode 🚀', 'const broken: number = "wrong"', 'test "checked" { assert broken == 1 }' }, file)
  vim.cmd('runtime plugin/tangi.lua')
  vim.cmd('filetype on')
  vim.cmd.edit(file)
  local buf = api.nvim_get_current_buf()
  assert(vim.wait(1000, function() return vim.fn.exists(':TangiCheck') == 2 end), 'commands not attached')
  local function task(command, line)
    api.nvim_set_current_buf(buf)
    vim.fn.setqflist({}, 'r')
    vim.cmd('Tangi' .. command)
    assert(vim.wait(10000, function() return #vim.fn.getqflist() > 0 end), command .. ' missing source diagnostics')
    local found
    for index, item in ipairs(vim.fn.getqflist()) do
      if item.type == 'E' and item.lnum == line then found = index; break end
    end
    assert(found, command .. ' lost source line')
    vim.cmd('cc ' .. found)
    assert(api.nvim_get_current_buf() == buf and api.nvim_win_get_cursor(0)[1] == line,
      command .. ' quickfix failed to navigate')
  end
  for _, command in ipairs({ 'Check', 'Build', 'Test' }) do task(command, 2) end
  api.nvim_set_current_buf(buf)
  api.nvim_buf_set_lines(buf, 0, -1, false, { 'test "broken" {', '  assert false', '}' })
  vim.cmd('silent write')
  task('Test', 2)
  local item = vim.fn.getqflist()[1]
  assert(item.col == 3 and item.text:find('assertion failed', 1, true), 'runtime assertion location missing')
  print('Real Neovim task diagnostics passed: check, build, test, assertion quickfix navigation')
end
local ok, err = xpcall(verify, debug.traceback)
vim.fn.delete(root, 'rf')
if not ok then error(err) end
