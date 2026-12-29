local M = {}
local options

-- Never require an optional provider: doing so can bypass its lazy-loader config.
function M.refresh()
  if not options then return end
  local mini = rawget(_G, "MiniIcons")
  if mini and mini.config then
    local config = mini.config
    local extension = config.extension or {}
    local filetype = config.filetype or {}
    if extension.tg == nil and filetype.tangi == nil then
      mini.setup(vim.tbl_deep_extend("keep", vim.deepcopy(config), {
        extension = { tg = { glyph = options.glyph, hl = "MiniIconsCyan" } },
        filetype = { tangi = { glyph = options.glyph, hl = "MiniIconsCyan" } },
      }))
    end
  end

  local dev = package.loaded["nvim-web-devicons"]
  -- mini.icons' devicons facade is handled by the real MiniIcons API above.
  if type(dev) ~= "table" or not dev.has_loaded or not dev.has_loaded() then return end
  if not dev.get_icons_by_extension or not dev.set_icon then return end
  local extensions = dev.get_icons_by_extension()
  local icons = dev.get_icons()
  if extensions.tg == nil and icons.tg == nil then
    local icon = { icon = options.glyph, color = "#20abc9", cterm_color = "38", name = "Tangi" }
    dev.set_icon({ tg = icon })
    extensions.tg = icon -- set_icon alone does not populate strict extension lookup.
  elseif extensions.tg == nil then
    extensions.tg = icons.tg
  end
  if dev.get_icon_name_by_filetype and dev.set_icon_by_filetype
      and dev.get_icon_name_by_filetype("tangi") == nil then
    dev.set_icon_by_filetype({ tangi = "tg" })
  end
end

function M.setup(config)
  local group = vim.api.nvim_create_augroup("TangiIcons", { clear = true })
  options = nil
  if config == false then return end
  options = vim.tbl_extend("force", { glyph = "󰆧" }, config or {})
  M.refresh()
  vim.api.nvim_create_autocmd({ "VimEnter", "BufEnter", "ColorScheme" }, {
    group = group,
    callback = function() vim.schedule(M.refresh) end,
  })
  vim.api.nvim_create_autocmd("User", {
    group = group, pattern = "LazyLoad",
    callback = function() vim.schedule(M.refresh) end,
  })
end

return M
