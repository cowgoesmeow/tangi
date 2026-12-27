-- nvim --headless -u NONE -i NONE -l scripts/verify-editor-commands.lua
local api = vim.api
vim.opt.runtimepath:prepend(vim.fn.getcwd() .. '/editors/neovim')
local root = vim.fn.tempname()
vim.fn.mkdir(root, 'p')
vim.fn.writefile({ '{}' }, root .. '/package.json')
vim.fn.writefile({ 'const answer = 42' }, root .. '/main.fl')
local function verify()
  vim.g.floe_lsp = false
  vim.g.floe_executable = '/custom/floe'
  vim.cmd('runtime plugin/floe.lua')
  vim.cmd('filetype on')
  vim.cmd.edit(root .. '/main.fl')
  local buf = api.nvim_get_current_buf()
  assert(vim.wait(1000, function() return require('floe').configured end))
  assert(vim.bo.filetype == 'floe')
  assert(#vim.lsp.get_clients() == 0, 'opt-out launched a client')
  for _, name in ipairs({ 'Format', 'Import', 'Annotate', 'Functions', 'Check', 'Build', 'Test', 'TestNearest', 'Info', 'Restart' }) do
    assert(vim.fn.exists(':Floe' .. name) == 2, name)
    assert(api.nvim_get_commands({})['Floe' .. name] == nil, 'command leaked globally: ' .. name)
  end
  assert(require('floe').config.cmd[1] == '/custom/floe')
  local lsp = require('floe.lsp')
  assert(lsp.contains('C:\\PROJECT\\src\\main.fl', 'c:/project', true), 'Windows path containment')
  assert(not lsp.contains('C:\\PROJECT-other\\main.fl', 'c:/project', true), 'Windows sibling containment')
  vim.fn.mkdir(root .. '/nested/src', 'p')
  vim.fn.writefile({ '{}' }, root .. '/nested/tsconfig.json')
  vim.fn.writefile({ '{}' }, root .. '/nested/src/bun.lock')
  local nested = api.nvim_create_buf(true, false)
  api.nvim_buf_set_name(nested, root .. '/nested/src/child.fl')
  assert(lsp.project_root(nested) == root, 'nested lockfile/tsconfig split package task root')
  vim.fn.delete(root .. '/package.json')
  assert(lsp.project_root(nested) == root .. '/nested', 'tsconfig fallback root')
  vim.fn.writefile({ '{}' }, root .. '/package.json')
  api.nvim_buf_delete(nested, { force = true })
  local original_start, original_clients = vim.lsp.start, vim.lsp.get_clients
  local starts = 0
  vim.lsp.start = function() starts = starts + 1 end
  vim.g.floe_lsp = nil
  vim.lsp.get_clients = function() return { { name = 'floe-lsp' } } end
  require('floe.lsp').attach(0, require('floe').config)
  assert(starts == 0, 'duplicated existing floe-lsp client')
  vim.lsp.get_clients = function() return {} end
  vim.lsp.config('floe-lsp', { cmd = { '/custom/floe', 'lsp' }, filetypes = {} })
  vim.lsp.enable('floe-lsp')
  require('floe.lsp').attach(0, require('floe').config)
  assert(starts == 0, 'duplicated enabled native configuration')
  vim.lsp.enable('floe-lsp', false)
  vim.g.floe_lsp = false
  require('floe').setup({ cmd = { '/manual/floe', 'lsp' }, settings = { custom = true } })
  assert(require('floe').config.cmd[1] == '/manual/floe' and require('floe').config.settings.custom)
  local requests, edits = {}, 0
  local client = { id = 100, name = 'floe-lsp', offset_encoding = 'utf-16' }
  function client:request(method, params, callback)
    requests[#requests + 1] = { method, params, callback }
  end
  vim.lsp.get_clients = function() return { client } end
  local original_apply = vim.lsp.util.apply_workspace_edit
  vim.lsp.util.apply_workspace_edit = function() edits = edits + 1 end
  vim.cmd.FloeAnnotate()
  assert(requests[1][2].context.only[1] == 'refactor.rewrite')
  requests[1][3](nil, { { title = 'Add inferred type annotation', edit = {} } })
  assert(edits == 1, 'annotation edit not applied')
  vim.cmd.FloeImport()
  assert(requests[2][2].context.only[1] == 'quickfix')
  api.nvim_buf_set_lines(0, 0, -1, false, { 'const changed = 0' })
  requests[2][3](nil, { { title = 'Import answer from "./answer"', edit = {} } })
  assert(edits == 1, 'stale import edit applied')
  local original_system = vim.system
  local tasks = {}
  vim.system = function(argv, opts, callback)
    tasks[#tasks + 1] = { argv, opts }
    callback({ code = 0, stdout = 'finished', stderr = '' })
  end
  vim.cmd.FloeCheck()
  assert(#tasks == 0, 'CLI ignored unsaved project buffer')
  vim.cmd('silent write')
  for _, command in ipairs({ 'Check', 'Build', 'Test' }) do vim.cmd('Floe' .. command) end
  assert(#tasks == 3 and tasks[1][1][2] == 'check' and tasks[2][1][2] == 'build' and tasks[3][1][2] == 'test')
  assert(tasks[1][2].cwd == root and tasks[1][1][1] == '/custom/floe')
  vim.wait(100, function() return vim.fn.getqflist({ title = 0 }).title == 'Floe test' end)
  api.nvim_set_current_buf(buf)
  local formats = 0
  local original_format = vim.lsp.buf.format
  vim.lsp.buf.format = function() formats = formats + 1 end
  vim.cmd('silent write')
  assert(formats == 0, 'format-on-save was not opt-in')
  vim.g.floe_format_on_save = true
  vim.cmd('silent write')
  vim.cmd.FloeFormat()
  assert(formats == 2, 'explicit and save formatting did not use attached client')
  vim.lsp.start, vim.lsp.get_clients = original_start, original_clients
  vim.lsp.util.apply_workspace_edit, vim.system, vim.lsp.buf.format = original_apply, original_system, original_format
  print('Editor commands passed: automatic setup, opt-out, manual config, native client ownership, annotations, stale edits, CLI cwd/unsaved guard, format opt-in')
end
local ok, err = xpcall(verify, debug.traceback)
vim.fn.delete(root, 'rf')
if not ok then error(err) end
