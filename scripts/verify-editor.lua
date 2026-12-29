-- Run from the checkout: nvim --headless -u NONE -i NONE -l scripts/verify-editor.lua
local root = vim.fn.tempname()
local file = root .. '/main.tg'
local cli = vim.fn.exepath('tangi')
local function verify()
  assert(cli ~= '', 'put the built tangi CLI on PATH')
  vim.opt.runtimepath:prepend(vim.fn.getcwd() .. '/editors/neovim')
  vim.cmd('filetype on')
  vim.fn.mkdir(root, 'p')
  vim.fn.writefile({ '{}' }, root .. '/bun.lock')
  vim.fn.writefile({ '{"name":"editor-smoke"}' }, root .. '/package.json')
  local sdk = root .. '/sdk.d.ts'
  local declaration = { '/** Keep the input type. */', 'export declare function identity<T>(value: T): T;' }
  vim.fn.writefile(declaration, sdk)
  local import = 'import trusted { identity } from "./sdk"'
  local good = 'export fn answer(): number { identity(42) }'
  vim.fn.writefile({ import, good }, file)
  local client
  require('tangi').setup({
    cmd = { cli, 'lsp' },
    auto_install_parser = false,
    -- Neovim on Linux leaves recursive watching opt-in.
    capabilities = { workspace = { didChangeWatchedFiles = { dynamicRegistration = true } } },
    on_attach = function(attached, buf)
      client = attached
      vim.api.nvim_create_autocmd('BufWritePre', {
        buffer = buf,
        callback = function()
          vim.lsp.buf.format({ bufnr = buf, id = attached.id, async = false, timeout_ms = 5000 })
        end,
      })
    end,
  })
  vim.cmd.edit(vim.fn.fnameescape(file))
  local buf = vim.api.nvim_get_current_buf()
  assert(vim.bo[buf].filetype == 'tangi', 'filetype detection')
  assert(vim.wait(10000, function() return client ~= nil end), 'Tangi did not attach')
  assert(client.config.root_dir == root, 'LSP did not select the package root')
  local function query(method, column)
    local response = assert(client:request_sync('textDocument/' .. method, {
      textDocument = { uri = vim.uri_from_bufnr(buf) }, position = { line = 1, character = column },
    }, 5000, buf))
    return assert(response.result, vim.inspect(response))
  end
  local column = good:find('identity', 1, true) - 1
  local target = query('definition', column)
  assert(target.uri == vim.uri_from_fname(sdk) and target.range.start.line == 1, vim.inspect(target))
  assert(vim.inspect(query('hover', column)):find('Keep the input type', 1, true), 'missing TS documentation')
  assert(query('signatureHelp', column + #'identity(').signatures[1].label:find('<T>', 1, true), 'generic signature')

  -- Only disk writes: Neovim must deliver the registered notifications and
  -- the server must publish a new answer for the unchanged importer.
  local function errors()
    return vim.diagnostic.get(buf, { severity = vim.diagnostic.severity.ERROR })
  end
  local changed, published
  vim.api.nvim_create_autocmd('LspNotify', {
    callback = function(event)
      if event.data.client_id == client.id and event.data.method == 'workspace/didChangeWatchedFiles' then
        for _, change in ipairs(event.data.params.changes) do
          changed = change.uri
        end
      end
    end,
  })
  vim.api.nvim_create_autocmd('DiagnosticChanged', {
    buffer = buf,
    callback = function() published = changed end,
  })
  local function write(path, lines, failing)
    changed, published = nil, nil
    vim.fn.writefile(lines, path)
    assert(vim.wait(10000, function()
      return published == vim.uri_from_fname(path) and (#errors() > 0) == failing
    end), path .. ': ' .. vim.inspect({ changed, published, errors() }))
  end
  write(sdk, { 'export declare function identity(value: string): string;' }, true)
  write(sdk, declaration, false)
  write(root .. '/package.json', { '{"name":"editor-smoke","version":"2.0.0"}' }, false)
  write(root .. '/bun.lock', { '{"lockfileVersion":1}' }, false)
  write(root .. '/tangi.jsonc', { '{"runtime":"es"}' }, false)

  -- A non-BMP character takes two LSP code units but four editor bytes.
  local bad = 'const result = ["𝄞", missing]'
  vim.api.nvim_buf_set_lines(buf, 1, -1, false, { bad })
  assert(vim.wait(10000, function()
    for _, diag in ipairs(errors()) do
      if diag.lnum == 1 and bad:sub(diag.col + 1, diag.end_col) == 'missing' then return true end
    end
  end), vim.inspect(errors()))
  assert(vim.fn.readfile(file)[2] == good, 'diagnostics must use the unsaved buffer')
  local checked = vim.system({ cli, 'check', file }, { cwd = root }):wait()
  assert(checked.code == 0, checked.stderr)
  vim.api.nvim_buf_set_lines(buf, 1, -1, false, { good, '// keep 𝄞', 'const   label="saved" // trailing' })
  assert(vim.wait(10000, function() return #errors() == 0 end), 'stale diagnostics after repair')
  vim.cmd('silent write')
  local saved = vim.fn.readfile(file)
  assert(vim.tbl_contains(saved, '// keep 𝄞') and vim.tbl_contains(saved, 'const label = "saved" // trailing'), vim.inspect(saved))
  vim.cmd('silent write')
  assert(vim.deep_equal(saved, vim.fn.readfile(file)), 'format-on-save was not stable')
  client:stop()
  print('Neovim passed: attachment, TS definitions/docs/signatures, UTF-16, unsaved edits, diagnostics, recovery, format-on-save')
end
local ok, err = xpcall(verify, debug.traceback)
vim.fn.delete(root, 'rf')
if not ok then error(err) end
