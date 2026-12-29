if vim.g.loaded_tangi then
  return
end
vim.g.loaded_tangi = 1
require("tangi.filetype").setup()

-- Defer until user configuration has had a chance to call setup().
vim.schedule(function()
  local tangi = require("tangi")
  if not tangi.configured then tangi.setup() end
end)
