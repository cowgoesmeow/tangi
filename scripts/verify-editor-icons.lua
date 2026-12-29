-- Isolated headless regression: nvim --headless -u NONE -i NONE -l scripts/verify-editor-icons.lua
local root = assert(vim.env.TANGI_EDITOR_ROOT or vim.fn.getcwd())
vim.opt.runtimepath:prepend(root .. "/editors/neovim")
require("tangi.filetype").setup()
local icons = require("tangi.icons")
local loads = 0
package.preload["nvim-web-devicons"] = function() loads = loads + 1; error("must not load") end
package.preload["mini.icons"] = function() loads = loads + 1; error("must not load") end
icons.setup({ glyph = "T" })
assert(loads == 0, "optional providers must not be required")

-- Provider contract fixtures cover lazy initialization and strict lookup separately.
local initialized, extensions, all, filetypes = false, {}, {}, {}
local dev = {
  has_loaded = function() return initialized end,
  get_icons_by_extension = function() return extensions end,
  get_icons = function() return all end,
  set_icon = function(values) all = vim.tbl_extend("force", all, values) end,
  get_icon_name_by_filetype = function(ft) return filetypes[ft] end,
  set_icon_by_filetype = function(values) filetypes = vim.tbl_extend("force", filetypes, values) end,
}
package.loaded["nvim-web-devicons"] = dev
icons.refresh()
assert(extensions.tg == nil, "must wait for user setup")
initialized = true
vim.api.nvim_exec_autocmds("User", { pattern = "LazyLoad" })
assert(vim.wait(1000, function() return extensions.tg ~= nil end))
assert(extensions.tg.icon == "T" and all.tg.icon == "T")
assert(filetypes.tangi == "tg")
extensions.tg = { icon = "CUSTOM" }
all.tg = extensions.tg
filetypes.tangi = "custom"
icons.refresh()
assert(extensions.tg.icon == "CUSTOM" and filetypes.tangi == "custom")
-- A legacy override is also used for strict extension requests.
extensions.tg = nil
icons.refresh()
assert(extensions.tg.icon == "CUSTOM")
icons.setup(false)
extensions.tg, all.tg = nil, nil
icons.refresh()
assert(extensions.tg == nil)
package.loaded["nvim-web-devicons"] = nil

local setups = 0
_G.MiniIcons = { config = { style = "ascii", extension = { lua = { glyph = "L" } }, filetype = {} } }
_G.MiniIcons.setup = function(config)
  setups = setups + 1
  _G.MiniIcons.config = config
end
icons.setup({ glyph = "T" })
assert(setups == 1)
assert(MiniIcons.config.extension.tg.glyph == "T")
assert(MiniIcons.config.filetype.tangi.glyph == "T")
assert(MiniIcons.config.style == "ascii" and MiniIcons.config.extension.lua.glyph == "L")
icons.refresh()
assert(setups == 1, "registration must be idempotent")
MiniIcons.config = { extension = {}, filetype = { tangi = { glyph = "USER" } } }
icons.refresh()
assert(setups == 1 and MiniIcons.config.filetype.tangi.glyph == "USER")
MiniIcons.config = { extension = { tg = { glyph = "USER" } }, filetype = {} }
icons.refresh()
assert(setups == 1 and MiniIcons.config.extension.tg.glyph == "USER")
-- Optional real-provider checks: point these at disposable plugin checkouts.
-- Neither provider is downloaded, installed or required by the plugin itself.
_G.MiniIcons = nil
if vim.env.TANGI_DEVICONS_RUNTIME then
  package.preload["nvim-web-devicons"] = nil
  vim.opt.runtimepath:prepend(vim.env.TANGI_DEVICONS_RUNTIME)
  local real = require("nvim-web-devicons")
  real.setup({})
  icons.setup({ glyph = "T" })
  assert(real.get_icon("example.tg", "tg", { strict = true }) == "T")
  assert(real.get_icon_by_filetype("tangi") == "T")
  real.set_icon({ tg = { icon = "USER", name = "UserTangi" } })
  real.get_icons_by_extension().tg = { icon = "USER", name = "UserTangi" }
  icons.refresh()
  assert(real.get_icon("example.tg", "tg", { strict = true }) == "USER")
  package.loaded["nvim-web-devicons"] = nil
end
if vim.env.TANGI_MINI_RUNTIME then
  package.preload["mini.icons"] = nil
  vim.opt.runtimepath:prepend(vim.env.TANGI_MINI_RUNTIME)
  local real = require("mini.icons")
  real.setup({ style = "ascii" })
  icons.setup({ glyph = "X" })
  assert(real.get("file", "example.tg") == "T", "mini ASCII fallback")
  real.setup({ extension = { tg = { glyph = "USER" } } })
  icons.refresh()
  assert(real.get("file", "example.tg") == "USER")
end
print("optional file icons: OK")
vim.cmd("qa!")