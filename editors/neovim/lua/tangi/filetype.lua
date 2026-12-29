local M = {}

function M.setup()
  vim.filetype.add({
    extension = {
      tg = "tangi",
    },
  })
end

return M
