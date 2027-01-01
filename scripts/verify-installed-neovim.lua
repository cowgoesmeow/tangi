-- Invoked by verify-installed-neovim.sh after normal package startup.
local api = vim.api
local function wait(label, predicate)
  assert(vim.wait(10000, predicate, 20), label)
end
local function verify()
  local buf = api.nvim_get_current_buf()
  local root = assert(vim.env.TANGI_PROOF_ROOT)
  wait('automatic plugin setup', function() return package.loaded.tangi and package.loaded.tangi.configured end)
  assert(vim.bo[buf].filetype == 'tangi', 'automatic filetype')
  local package_root = vim.fn.stdpath('data') .. '/site/pack/tangi/start/tangi'
  assert(vim.fn.filereadable(package_root .. '/.tangi-managed') == 1, 'managed package missing')
  for _, path in ipairs(api.nvim_list_runtime_paths()) do
    assert(not path:match('/editors/neovim$'), 'source runtime leaked into installed proof')
  end
  local commands = { 'Format', 'Import', 'Annotate', 'Functions', 'Check', 'Build', 'Test', 'TestNearest', 'Info', 'Restart' }
  local local_commands = api.nvim_buf_get_commands(buf, {})
  local global_commands = api.nvim_get_commands({})
  for _, command in ipairs(commands) do
    assert(local_commands['Tangi' .. command], 'missing buffer command ' .. command)
    assert(not global_commands['Tangi' .. command], 'global command ' .. command)
  end
  if vim.env.TANGI_PROOF_OPTOUT == '1' then
    vim.wait(200)
    assert(#vim.lsp.get_clients({ bufnr = buf }) == 0, 'opt-out started language server')
    print('Installed Neovim opt-out passed')
    return
  end
  local function client()
    for _, attached in ipairs(vim.lsp.get_clients({ bufnr = buf })) do
      if attached.name == 'tangi' or attached.name == 'tangi-lsp' then return attached end
    end
  end
  wait('automatic LSP attachment', function() return client() and client().initialized end)
  assert(#vim.lsp.get_clients({ bufnr = buf }) == 1, 'duplicate client')
  assert(client().config.root_dir == root, 'wrong project root')
  local version = vim.system({ vim.env.TANGI_PROOF_CLI, '--version' }, { text = true }):wait()
  assert(version.code == 0 and version.stdout:find(require('tangi').version, 1, true), version.stdout)
  assert(client().server_info.version == require('tangi').version, 'LSP version mismatch')
  local parser = vim.treesitter.get_parser(buf, 'tangi')
  assert(not parser:parse()[1]:root():has_error(), 'installed parser rejected fixture')
  assert(vim.treesitter.highlighter.active[buf], 'startup buffer was not highlighted')
  for _, kind in ipairs({ 'highlights', 'indents', 'tags' }) do
    local query = assert(vim.treesitter.query.get('tangi', kind), 'missing ' .. kind)
    local captures = 0
    for _ in query:iter_captures(parser:parse()[1]:root(), buf, 0, -1) do captures = captures + 1 end
    assert(captures > 0, kind .. ' produced no captures')
  end
  assert(require('tangi.compat').parser().status == 'compatible', 'parser compatibility')
  vim.cmd('checkhealth tangi')
  wait('health report', function()
    return table.concat(api.nvim_buf_get_lines(0, 0, -1, false), '\n'):find('Running LSP: compatible', 1, true) ~= nil
  end)
  local health = table.concat(api.nvim_buf_get_lines(0, 0, -1, false), '\n')
  assert(health:find('CLI: compatible', 1, true) and health:find('Loaded parser: compatible', 1, true), health)
  api.nvim_set_current_buf(buf)
  vim.cmd.edit(root .. '/helper.tg')
  local helper_buf = api.nvim_get_current_buf()
  wait('helper attachment', function() return vim.lsp.buf_is_attached(helper_buf, client().id) end)
  local helper_symbols = client():request_sync('textDocument/documentSymbol', {
    textDocument = { uri = vim.uri_from_bufnr(helper_buf) },
  }, 5000, helper_buf)
  assert(helper_symbols and helper_symbols.result and #helper_symbols.result > 0, 'helper not indexed')
  api.nvim_set_current_buf(buf)
  -- Real server completion on an unsaved line.
  api.nvim_buf_set_lines(buf, -1, -1, false, { 'const completed = hel' })
  wait('unsaved completion analysis', function()
    for _, diagnostic in ipairs(vim.diagnostic.get(buf)) do
      if diagnostic.lnum == 4 and diagnostic.message:find('hel', 1, true) then return true end
    end
  end)
  local completion = client():request_sync('textDocument/completion', {
    textDocument = { uri = vim.uri_from_bufnr(buf) }, position = { line = 4, character = 21 },
  }, 5000, buf)
  assert(completion and not completion.err, vim.inspect(completion))
  local found = false
  for _, item in ipairs((completion.result or {}).items or completion.result or {}) do
    if item.label == 'helper' then found = true end
  end
  assert(found, 'installed completion missed project helper: ' .. vim.inspect(completion))
  api.nvim_buf_set_lines(buf, 4, -1, false, {})
  -- An incomplete edit must not suggest cases from an unrelated visible union.
  api.nvim_buf_set_lines(buf, 4, -1, false, {
    'enum Paint { Red, Blue, }',
    'const current: Option<number> = Some(2)',
    'const choice = match current {',
    '    ',
  })
  wait('match edit diagnostics', function()
    for _, diagnostic in ipairs(vim.diagnostic.get(buf)) do
      if diagnostic.lnum >= 6 then return true end
    end
  end)
  local arms = client():request_sync('textDocument/completion', {
    textDocument = { uri = vim.uri_from_bufnr(buf) }, position = { line = 7, character = 4 },
  }, 5000, buf)
  assert(arms and not arms.err, vim.inspect(arms))
  local cases = {}
  for _, item in ipairs((arms.result or {}).items or arms.result or {}) do
    if item.insertTextFormat == 2 and (item.insertText or ''):find(' -> ', 1, true) then
      cases[item.label] = true
    end
  end
  assert(cases.Some and cases.None and not cases.Red and not cases.Blue, vim.inspect(cases))
  api.nvim_buf_set_lines(buf, 4, -1, false, {})
  api.nvim_win_set_cursor(0, { 1, 7 })
  vim.cmd.TangiAnnotate()
  wait('annotation edit', function()
    return api.nvim_buf_get_lines(buf, 0, 1, false)[1] == 'const answer: 42 = 42'
  end)
  api.nvim_buf_set_lines(buf, -1, -1, false, { 'const imported = helper(1)' })
  api.nvim_win_set_cursor(0, { 5, 18 })
  wait('missing-import diagnostic', function()
    for _, diagnostic in ipairs(vim.diagnostic.get(buf)) do
      if diagnostic.message:find('helper', 1, true) then return true end
    end
  end)
  vim.cmd.TangiImport()
  wait('import edit', function()
    return table.concat(api.nvim_buf_get_lines(buf, 0, -1, false), '\n'):find('import { helper }', 1, true) ~= nil
  end)
  api.nvim_buf_set_lines(buf, -1, -1, false, { 'const   formatted=1' })
  vim.cmd.TangiFormat()
  assert(api.nvim_buf_get_lines(buf, -2, -1, false)[1] == 'const formatted = 1', 'explicit formatting')
  vim.cmd('silent write')
  local snapshot = vim.fn.readfile(root .. '/main.tg')
  api.nvim_buf_set_lines(buf, -1, -1, false, { 'const   untouched=2' })
  vim.cmd('silent write')
  assert(vim.fn.readfile(root .. '/main.tg')[#snapshot + 1] == 'const   untouched=2', 'format-on-save not opt-in')
  vim.g.tangi_format_on_save = true
  vim.cmd('silent write')
  assert(vim.tbl_contains(vim.fn.readfile(root .. '/main.tg'), 'const untouched = 2'),
    'opt-in save formatting: ' .. vim.inspect(vim.fn.readfile(root .. '/main.tg')))
  vim.cmd.TangiFunctions()
  wait('function listing', function() return vim.fn.getqflist({ title = 0 }).title == 'Tangi functions' end)
  local found_twice = false
  for _, item in ipairs(vim.fn.getqflist()) do if item.text == 'twice' then found_twice = true end end
  assert(found_twice, 'function listing omitted twice')
  api.nvim_set_current_buf(buf)
  vim.cmd.TangiInfo()
  local old_id = client().id
  vim.cmd.TangiRestart()
  wait('restarted LSP', function() return client() and client().id ~= old_id and client().initialized end)
  local original_notify = vim.notify
  local last_task, duplicate
  vim.notify = function(message, level, opts)
    if type(message) == 'string' and message:match('^Tangi %w+ exited ') then last_task = message end
    if type(message) == 'string' and message:find('duplicate test name', 1, true) then duplicate = true end
    original_notify(message, level, opts)
  end
  local function task(command, name)
    last_task = nil
    api.nvim_set_current_buf(buf)
    vim.cmd(command)
    wait(command .. ' completion', function() return last_task ~= nil end)
    assert(last_task == 'Tangi ' .. name .. ' exited 0', last_task)
  end
  task('TangiCheck', 'check')
  task('TangiBuild', 'build')
  task('TangiTest', 'test')
  if vim.env.TANGI_PREVIOUS_BIN then
    -- The prior parser predates numeric literal annotations. Roll the source
    -- back together with the compiler, then restore the exact edited buffer.
    api.nvim_set_current_buf(buf)
    local candidate_lines = api.nvim_buf_get_lines(buf, 0, -1, false)
    local previous_lines = vim.deepcopy(candidate_lines)
    for i, line in ipairs(previous_lines) do
      if line == 'const answer: 42 = 42' then previous_lines[i] = 'const answer = 42' end
    end
    api.nvim_buf_set_lines(buf, 0, -1, false, previous_lines)
    vim.cmd('silent write')
    vim.g.tangi_executable = vim.env.TANGI_PREVIOUS_BIN
    local previous_id = client().id
    api.nvim_set_current_buf(buf)
    vim.cmd.TangiRestart()
    wait('rollback LSP', function() return client() and client().id ~= previous_id and client().initialized end)
    assert(client().config.cmd[1] == vim.env.TANGI_PREVIOUS_BIN, 'rollback task/server executable disagreement')
    local previous_version = vim.system({ vim.env.TANGI_PREVIOUS_BIN, '--version' }, { text = true }):wait()
    assert(previous_version.code == 0 and previous_version.stdout:find(client().server_info.version, 1, true),
      'rollback running server version mismatch')
    task('TangiCheck', 'check')
    task('TangiBuild', 'build')
    task('TangiTest', 'test')
    vim.g.tangi_executable = vim.env.TANGI_PROOF_CLI
    api.nvim_set_current_buf(buf)
    api.nvim_buf_set_lines(buf, 0, -1, false, candidate_lines)
    vim.cmd('silent write')
    local rollback_id = client().id
    api.nvim_set_current_buf(buf)
    vim.cmd.TangiRestart()
    wait('candidate LSP restored', function() return client() and client().id ~= rollback_id and client().initialized end)
    assert(client().config.cmd[1] == vim.env.TANGI_PROOF_CLI, 'candidate task/server executable disagreement')
  end
  api.nvim_set_current_buf(buf)
  local lines = api.nvim_buf_get_lines(buf, 0, -1, false)
  local selected_row, sibling_row
  for row, line in ipairs(lines) do
    if line:find('test "selected sibling"', 1, true) then
      lines[row] = line:gsub('selected sibling', 'selected 🚀 sibling')
      sibling_row = row
    end
    if line:find('test "selected"', 1, true) then
      lines[row] = line:gsub('"selected"', '"selected \\u{1F680}"')
      selected_row = row
    end
  end
  assert(lines[assert(sibling_row) + 1]:find('assert true', 1, true), 'expected formatted sibling assertion')
  lines[sibling_row + 1] = '    assert false'
  api.nvim_buf_set_lines(buf, 0, -1, false, lines)
  vim.cmd('silent write')
  last_task = nil
  vim.cmd.TangiTest()
  wait('failing sibling', function() return last_task ~= nil end)
  assert(last_task:match('^Tangi test exited [1-9]'), last_task)
  local rejected = false
  for _, item in ipairs(vim.fn.getqflist()) do
    if item.type == 'E' and item.lnum == sibling_row + 1 and item.text:find('assertion failed', 1, true) then
      rejected = true
    end
  end
  assert(rejected, 'full suite did not report the sibling assertion')
  api.nvim_set_current_buf(buf)
  parser:parse()
  api.nvim_win_set_cursor(0, { assert(selected_row), 20 })
  task('TangiTestNearest', 'test')
  api.nvim_set_current_buf(buf)
  api.nvim_win_set_cursor(0, { selected_row, 20 })
  -- A substring filter would also run the failing sibling. A duplicate exact
  -- name must be rejected before either test is launched.
  api.nvim_buf_set_lines(buf, -1, -1, false, { 'test "selected 🚀" { assert false }' })
  vim.cmd('silent write')
  parser:parse()
  last_task = nil
  vim.cmd.TangiTestNearest()
  assert(duplicate and last_task == nil, 'ambiguous test selection was not rejected')

  vim.notify = original_notify
  print('Installed Neovim passed: runtime-only auto LSP, completion, parser/highlights/indents/tags, health versions, ten buffer commands, real actions, restart, tasks and exact nearest')
end
local ok, err = xpcall(verify, debug.traceback)
if not ok then
  api.nvim_err_writeln(err)
  vim.cmd('cquit 1')
end
