local M = {}
M.version = require("tangi.compat").version

local defaults = {
  cmd = nil,
  root_markers = { "tangi.config.tg", "tangi.jsonc", "package.json", "bun.lock", "bun.lockb", ".git" },
  on_attach = nil,
  capabilities = nil,
}

M.config = vim.deepcopy(defaults)
-- cmd is the LSP argv; retain wrapper arguments and replace only its final lsp.
function M.command(command)
  local argv
  if vim.g.tangi_executable then
    argv = { vim.g.tangi_executable }
  else
    argv = vim.list_extend({}, M.config.cmd or { 'tangi', 'lsp' })
    if argv[#argv] == 'lsp' then table.remove(argv) end
  end
  argv[#argv + 1] = command
  return argv
end

function M.setup(opts)
  if vim.fn.has("nvim-0.11") == 0 then error("Tangi requires Neovim 0.11 or newer") end
  defaults.cmd = { vim.g.tangi_executable or "tangi", "lsp" }
  M.config = vim.tbl_deep_extend("force", vim.deepcopy(defaults), opts or {})
  M.configured = true

  require("tangi.filetype").setup()
  require("tangi.treesitter").setup()
  require("tangi.commands").setup()
  require("tangi.lsp").setup(M.config)
  vim.api.nvim_create_user_command("TangiUpdateParser", function()
    require("tangi.treesitter").update()
  end, { desc = "Explicitly rebuild the Tangi parser; restart Neovim afterward", force = true })
end

return M
