if vim.g.loaded_floe then
  return
end
vim.g.loaded_floe = 1
require("floe.filetype").setup()

-- Defer until user configuration has had a chance to call setup().
vim.schedule(function()
  local floe = require("floe")
  if not floe.configured then floe.setup() end
end)
