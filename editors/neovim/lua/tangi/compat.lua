local M = { version = "0.51.0", compatibility = "tangi-0.51" }

-- Exercise the loaded language, not a sidecar beside a possibly shadowed parser.
M.samples = {
  { "use", "use resource <- open()" },
  { "collect", "const xs = collect { 1 }" },
  { "await", "const result = input.await?" },
  { "type", "type Count = number" },
  { "struct", "struct Point { x: number }" },
  { "enum", "enum Id { Id(string), }" },
  { "impl", "impl string { fn identity(self): string { self } }" },
  { "brand", "#[opaque] brand Id = string" },
  { "assert", "test \"health\" { assert true }" },
  { "fn", "fn identity<T>(value: T): T { value }" },
  { "const", "const identity = (value) => value" },
  { "let", "fn counter() { let count = 0 count = count + 1 count }" },
}

function M.parser()
  local files = vim.api.nvim_get_runtime_file("parser/tangi.*", true)
  local ok, parser = pcall(vim.treesitter.get_string_parser, "const x = 1", "tangi")
  if not ok then
    return { status = #files == 0 and "absent" or "unknown", version = "unknown", detail = tostring(parser) }
  end
  local info_ok, info = pcall(vim.treesitter.language.inspect, "tangi")
  local abi = info_ok and (info.abi_version or info._abi_version) or "unknown"
  local query_ok, query = pcall(vim.treesitter.query.get, "tangi", "highlights")
  if not query_ok then
    return { status = "stale", version = "unknown", detail = "loaded parser and highlight queries are incompatible; " .. tostring(query) }
  end
  if not query then
    return { status = "unknown", version = "unknown", detail = "highlight queries unavailable; parser compatibility unverified" }
  end
  for _, sample in ipairs(M.samples) do
    local source, keyword = sample[2], sample[1]
    local parsed, language = pcall(vim.treesitter.get_string_parser, source, "tangi")
    if not parsed then
      return { status = "stale", version = "unknown", detail = tostring(language) }
    end
    local tree = language:parse()[1]
    local captured = false
    for id, node in query:iter_captures(tree:root(), source, 0, -1) do
      if query.captures[id] == "keyword" and vim.treesitter.get_node_text(node, source) == keyword then
        captured = true
      end
    end
    if tree:root():has_error() or not captured then
      return { status = "stale", version = "unknown", detail = "loaded parser/queries fail " .. keyword .. " keyword capture (ABI " .. tostring(abi) .. ")" }
    end
  end
  return { status = "compatible", version = "unknown", detail = M.compatibility .. " keyword captures verified; ABI " .. tostring(abi) .. "; runtime candidate " .. (files[1] or "unknown") }
end

function M.compare(version, expected)
  if not version or version == "" then return "unknown" end
  if version == expected then return "compatible" end
  return "stale"
end

function M.report(expected, isolated)
  local lines = {}
  local function add(name, status, version, detail)
    lines[#lines + 1] = name .. ": " .. status .. " (version " .. (version or "unknown") .. ")" .. (detail and "; " .. detail or "")
  end
  local plugin_ok, plugin = pcall(require, "tangi")
  add("Neovim plugin", plugin_ok and M.compare(plugin.version, expected) or (isolated and "unknown" or "absent"), plugin_ok and plugin.version or nil)
  local clients = vim.lsp.get_clients and vim.lsp.get_clients() or vim.lsp.get_active_clients()
  local found = false
  for _, client in ipairs(clients) do
    if client.name == "tangi" or (client.server_info and client.server_info.name == "tangi-lsp") then
      found = true
      local version = client.server_info and client.server_info.version
      add("Running LSP", M.compare(version, expected), version, "client " .. client.id)
    end
  end
  if not found then add("Running LSP", isolated and "unknown" or "absent", nil, isolated and "use :checkhealth tangi in the running session" or "no Tangi client in this session") end
  local parser = M.parser()
  add("Loaded parser", parser.status, parser.version, parser.detail)
  return lines
end

return M
