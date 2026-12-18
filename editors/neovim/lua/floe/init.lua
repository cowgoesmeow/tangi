local M = {}
M.version = require("floe.compat").version

local defaults = {
  cmd = { "floe", "lsp" },
  root_markers = { "floe.config.fl", "floe.jsonc", "package.json", "bun.lock", "bun.lockb", ".git" },
  on_attach = nil,
  capabilities = nil,
}

M.config = vim.deepcopy(defaults)

function M.setup(opts)
  M.config = vim.tbl_deep_extend("force", vim.deepcopy(defaults), opts or {})

  require("floe.filetype").setup()
  require("floe.treesitter").setup()
  require("floe.lsp").setup(M.config)
  vim.api.nvim_create_user_command("FloeUpdateParser", function()
    require("floe.treesitter").update()
  end, { desc = "Explicitly rebuild the Floe parser; restart Neovim afterward", force = true })
end

return M
