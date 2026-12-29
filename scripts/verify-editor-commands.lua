-- nvim --headless -u NONE -i NONE -l scripts/verify-editor-commands.lua
local api = vim.api
vim.opt.runtimepath:prepend(vim.fn.getcwd() .. '/editors/neovim')
local root = vim.fn.tempname()
local linked, unrelated = root .. '-linked.d.ts', root .. '-unrelated.tg'
vim.fn.mkdir(root, 'p')
vim.fn.writefile({ '{}' }, root .. '/package.json')
vim.fn.writefile({ 'const answer = 42' }, root .. '/main.tg')
local function verify()
  vim.g.tangi_lsp = false
  vim.g.tangi_executable = '/custom/tangi'
  vim.cmd('runtime plugin/tangi.lua')
  vim.cmd('filetype on')
  vim.cmd.edit(root .. '/main.tg')
  local buf = api.nvim_get_current_buf()
  assert(vim.wait(1000, function() return require('tangi').configured end))
  assert(vim.bo.filetype == 'tangi')
  assert(#vim.lsp.get_clients() == 0, 'opt-out launched a client')
  for _, name in ipairs({ 'Format', 'Import', 'Annotate', 'Functions', 'Check', 'Build', 'Test', 'TestNearest', 'Info', 'Restart' }) do
    assert(vim.fn.exists(':Tangi' .. name) == 2, name)
    assert(api.nvim_get_commands({})['Tangi' .. name] == nil, 'command leaked globally: ' .. name)
  end
  assert(require('tangi').config.cmd[1] == '/custom/tangi')
  local lsp = require('tangi.lsp')
  assert(lsp.contains('C:\\PROJECT\\src\\main.tg', 'c:/project', true), 'Windows path containment')
  assert(not lsp.contains('C:\\PROJECT-other\\main.tg', 'c:/project', true), 'Windows sibling containment')
  vim.fn.mkdir(root .. '/nested/src', 'p')
  vim.fn.writefile({ '{}' }, root .. '/nested/tsconfig.json')
  vim.fn.writefile({ '{}' }, root .. '/nested/src/bun.lock')
  local nested = api.nvim_create_buf(true, false)
  api.nvim_buf_set_name(nested, root .. '/nested/src/child.tg')
  assert(lsp.project_root(nested) == root, 'nested lockfile/tsconfig split package task root')
  vim.fn.delete(root .. '/package.json')
  assert(lsp.project_root(nested) == root .. '/nested', 'tsconfig fallback root')
  vim.fn.writefile({ '{}' }, root .. '/package.json')
  api.nvim_buf_delete(nested, { force = true })
  local original_start, original_clients = vim.lsp.start, vim.lsp.get_clients
  local starts = 0
  vim.lsp.start = function() starts = starts + 1 end
  vim.g.tangi_lsp = nil
  vim.lsp.get_clients = function() return { { name = 'tangi-lsp' } } end
  require('tangi.lsp').attach(0, require('tangi').config)
  assert(starts == 0, 'duplicated existing tangi-lsp client')
  vim.lsp.get_clients = function() return {} end
  vim.lsp.config('tangi-lsp', { cmd = { '/custom/tangi', 'lsp' }, filetypes = {} })
  vim.lsp.enable('tangi-lsp')
  require('tangi.lsp').attach(0, require('tangi').config)
  assert(starts == 0, 'duplicated enabled native configuration')
  vim.lsp.enable('tangi-lsp', false)
  vim.g.tangi_lsp = false
  require('tangi').setup({ cmd = { '/manual/tangi', 'lsp' }, settings = { custom = true } })
  assert(require('tangi').config.cmd[1] == '/manual/tangi' and require('tangi').config.settings.custom)
  local requests, edits = {}, 0
  local client = { id = 100, name = 'tangi-lsp', offset_encoding = 'utf-16' }
  function client:request(method, params, callback)
    requests[#requests + 1] = { method, params, callback }
  end
  vim.lsp.get_clients = function() return { client } end
  local original_apply = vim.lsp.util.apply_workspace_edit
  vim.lsp.util.apply_workspace_edit = function() edits = edits + 1 end
  vim.cmd.TangiAnnotate()
  assert(vim.wait(1000, function() return requests[1] ~= nil end), 'annotation request')
  assert(requests[1][2].context.only[1] == 'refactor.rewrite')
  requests[1][3](nil, { { title = 'Add inferred type annotation', edit = {} } })
  assert(vim.wait(1000, function() return edits == 1 end), 'annotation edit not applied')
  vim.cmd.TangiImport()
  assert(vim.wait(1000, function() return requests[2] ~= nil end), 'import request')
  assert(requests[2][2].context.only[1] == 'quickfix')
  api.nvim_buf_set_lines(0, 0, -1, false, { 'const changed = 0' })
  requests[2][3](nil, { { title = 'Import answer from "./answer"', edit = {} } })
  assert(edits == 1, 'stale import edit applied')
  vim.fn.writefile({ 'export type Linked = number' }, linked)
  api.nvim_buf_set_lines(buf, 0, -1, false, {
    'import { Linked } from "../' .. vim.fs.basename(linked):gsub('%.d%.ts$', '') .. '"',
    'const changed = 0',
  })
  vim.cmd('silent write')
  local original_select, notify_before_linked = vim.ui.select, vim.notify
  local choose, rejected
  vim.ui.select = function(_, _, callback) choose = callback end
  vim.notify = function(message)
    if tostring(message):find('inputs changed', 1, true) then rejected = true end
  end
  vim.cmd.TangiAnnotate()
  assert(vim.wait(1000, function() return requests[3] ~= nil end), 'linked annotation request')
  local choices = {
    { title = 'Add inferred type annotation', edit = {} },
    { title = 'Add inferred type annotation', edit = {} },
  }
  requests[3][3](nil, choices)
  assert(choose, 'annotation choices were not shown')
  vim.fn.writefile({ 'export type Linked = string' }, linked)
  choose(choices[1])
  assert(vim.wait(1000, function() return rejected end), 'linked disk edit did not reject the selected action')
  assert(edits == 1, 'linked stale selected action was applied')
  vim.ui.select = original_select
  vim.cmd.TangiAnnotate()
  assert(vim.wait(1000, function() return requests[4] ~= nil end), 'unrelated annotation request')
  vim.fn.writefile({ 'const unrelated = 1' }, unrelated)
  requests[4][3](nil, { { title = 'Add inferred type annotation', edit = {} } })
  assert(vim.wait(1000, function() return edits == 2 end), 'unrelated sibling discarded a valid action')
  vim.notify = notify_before_linked
  local original_system = vim.system
  local tasks = {}
  local task_severity, task_stderr = 'Error', 'not a diagnostic'
  vim.system = function(argv, opts, callback)
    if argv[3] == '--help' then callback({ code = 0, stdout = '--diagnostics-json' }); return end
    tasks[#tasks + 1] = { argv, opts }
    callback({ code = 1, stdout = 'human status output', stderr = vim.json.encode({
      type = 'diagnostic', file = 'main.tg', line = 1, column = 7,
      severity = task_severity, message = 'structured failure',
    }) .. '\n' .. task_stderr })
  end
  vim.cmd.TangiCheck()
  assert(#tasks == 0, 'CLI ignored unsaved project buffer')
  vim.cmd('silent write')
  local function run_task(command)
    api.nvim_set_current_buf(buf)
    local count = #tasks
    vim.cmd('Tangi' .. command)
    assert(vim.wait(1000, function() return #tasks == count + 1 end), command)
  end
  for _, command in ipairs({ 'Check', 'Build', 'Test' }) do run_task(command) end
  assert(#tasks == 3 and tasks[1][1][2] == 'check' and tasks[2][1][2] == 'build' and tasks[3][1][2] == 'test')
  assert(tasks[1][2].cwd == root and tasks[1][1][1] == '/custom/tangi')
  vim.wait(100, function() return vim.fn.getqflist({ title = 0 }).title == 'Tangi test' end)
  local quickfix = vim.fn.getqflist()
  assert(#quickfix == 1 and quickfix[1].lnum == 1 and quickfix[1].col == 7
    and api.nvim_buf_get_name(quickfix[1].bufnr) == root .. '/main.tg'
    and quickfix[1].text == 'structured failure', 'task failure is not navigable')
  assert(tasks[1][1][3] == '--diagnostics-json', 'task parsed human diagnostics')
  vim.cmd('cc')
  assert(api.nvim_get_current_buf() == buf and api.nvim_win_get_cursor(0)[2] == 6,
    'quickfix did not jump to the structured source column')
  api.nvim_set_current_buf(buf)
  local original_notify, notifications = vim.notify, {}
  vim.notify = function(message, level) notifications[#notifications + 1] = { message, level } end
  task_severity, task_stderr = 'Warning', 'required host unavailable'
  vim.cmd.TangiCheck()
  assert(vim.wait(1000, function() return #notifications >= 2 end), 'failed task did not notify')
  assert(vim.fn.getqflist()[1].type == 'W', 'warning was discarded alongside host failure')
  assert(notifications[1][1]:find(task_stderr, 1, true) and notifications[1][2] == vim.log.levels.ERROR,
    'structured warning concealed the host failure')
  vim.notify, task_severity, task_stderr = original_notify, 'Error', 'not a diagnostic'
  api.nvim_set_current_buf(buf)
  local original_node, original_text = vim.treesitter.get_node, vim.treesitter.get_node_text
  local literal
  vim.treesitter.get_node = function()
    return { type = function() return 'test_block' end, field = function() return { {} } end,
      parent = function() return { iter_children = function() return ipairs({}) end } end }
  end
  vim.treesitter.get_node_text = function() return literal end
  for _, escaped in ipairs({ '\\u0000', '\\u{0}', '\\0' }) do
    literal = '"selected' .. escaped .. '"'
    local count = #tasks
    vim.cmd.TangiTestNearest()
    assert(#tasks == count, 'nearest launched a shortened NUL-containing name: ' .. escaped)
  end
  literal = '"selected \\u{1F680}"'
  run_task('TestNearest')
  assert(tasks[#tasks][1][4] == '--filter=selected 🚀' and tasks[#tasks][1][5] == '--exact',
    'nearest lost decoded Unicode or exact filtering')
  local unicode = tasks[#tasks][1]
  literal = '"--help"'
  run_task('TestNearest')
  local flag = tasks[#tasks][1]
  vim.treesitter.get_node, vim.treesitter.get_node_text = original_node, original_text
  vim.wait(100)
  if vim.env.TANGI_PROOF_CLI then
    local fixture = root .. '/nearest.tg'
    vim.fn.writefile({
      'test "selected \\u{1F680}" { assert true }',
      'test "selected \\u{1F680} sibling" { assert false }',
      'test "--help" { assert true }',
      'test "--help sibling" { assert false }',
    }, fixture)
    for _, case in ipairs({ { unicode, 'selected 🚀' }, { flag, '--help' } }) do
      local argv = vim.deepcopy(case[1])
      argv[1], argv[3] = vim.env.TANGI_PROOF_CLI, fixture
      local result = original_system(argv, { cwd = root, text = true }):wait()
      local output = (result.stdout or '') .. (result.stderr or '')
      assert(result.code == 0 and output:find('PASS ' .. case[2], 1, true), output)
    end
  end
  api.nvim_set_current_buf(buf)
  vim.cmd('runtime plugin/tangi_navigation.lua')
  vim.fn.writefile({ 'export { answer } from "./main.tg"' }, root .. '/bridge.ts')
  vim.fn.writefile({ 'import { answer } from "../bridge"' }, root .. '/nested/main.ts')
  vim.cmd.edit(root .. '/bridge.ts')
  local bridge = api.nvim_get_current_buf()
  vim.cmd.edit(root .. '/nested/main.ts')
  local source = api.nvim_get_current_buf()
  vim.bo[source].filetype = 'typescript'
  local function blocked(label)
    local count = #tasks
    vim.cmd.TangiDefinition()
    assert(#tasks == count, label)
  end
  api.nvim_buf_set_lines(bridge, 0, -1, false, { 'export const answer = 0' })
  blocked('navigation ignored unsaved intermediate outside nested tsconfig')
  vim.bo[bridge].modified = false
  local navigation_callback
  vim.system = function(argv, opts, callback)
    tasks[#tasks + 1] = { argv, opts }
    navigation_callback = callback
  end
  vim.cmd.TangiDefinition()
  assert(tasks[#tasks][2].cwd == root, 'nested tsconfig narrowed navigation package')
  api.nvim_buf_set_lines(bridge, 0, -1, false, { 'export const answer = 1' })
  navigation_callback({ code = 0, stdout = vim.json.encode({
    { path = root .. '/main.tg', row = 1, column = 0 },
  }) })
  vim.wait(100, function() return api.nvim_get_current_buf() ~= source end)
  assert(api.nvim_get_current_buf() == source, 'navigation used stale intermediate after request')
  vim.bo[bridge].modified = false
  vim.fn.writefile({ '{"workspaces":["packages/*"]}' }, root .. '/package.json')
  vim.fn.mkdir(root .. '/packages/app/nested', 'p')
  vim.fn.writefile({ '{}' }, root .. '/packages/app/package.json')
  vim.fn.writefile({ '{}' }, root .. '/packages/app/nested/tsconfig.json')
  vim.fn.writefile({ 'import { answer } from "../../../bridge"' }, root .. '/packages/app/nested/main.ts')
  vim.cmd.edit(root .. '/packages/app/nested/main.ts')
  vim.bo.filetype = 'typescript'
  api.nvim_buf_set_lines(bridge, 0, -1, false, { 'export const answer = 2' })
  blocked('navigation ignored unsaved workspace intermediate outside package')
  vim.bo[bridge].modified = false
  vim.cmd.TangiDefinition()
  assert(tasks[#tasks][2].cwd == root, 'navigation did not select workspace owner')
  api.nvim_set_current_buf(buf)
  local formats = 0
  local original_format = vim.lsp.buf.format
  vim.lsp.buf.format = function() formats = formats + 1 end
  vim.cmd('silent write')
  assert(formats == 0, 'format-on-save was not opt-in')
  vim.g.tangi_format_on_save = true
  vim.cmd('silent write')
  vim.cmd.TangiFormat()
  assert(formats == 2, 'explicit and save formatting did not use attached client')
  vim.lsp.start, vim.lsp.get_clients = original_start, original_clients
  vim.lsp.util.apply_workspace_edit, vim.system, vim.lsp.buf.format = original_apply, original_system, original_format
  print('Editor commands passed: setup, client ownership, actions, task guards, Unicode/NUL nearest, package/workspace navigation guards, format opt-in')
end
local ok, err = xpcall(verify, debug.traceback)
vim.fn.delete(root, 'rf')
vim.fn.delete(linked)
vim.fn.delete(unrelated)
if not ok then error(err) end
