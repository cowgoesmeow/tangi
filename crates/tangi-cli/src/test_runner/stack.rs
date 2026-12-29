use std::path::Path;

use anyhow::Result;
use oxc_sourcemap::SourceMap;
use serde_json::json;

/// Embed source locations for the emitted Tangi/TypeScript graph; never read runtime paths.
pub(crate) fn mapper(
    artifacts: &std::collections::BTreeMap<std::path::PathBuf, String>,
    originals: &std::collections::BTreeMap<std::path::PathBuf, std::path::PathBuf>,
    entry: &Path,
    root: &Path,
) -> Result<String> {
    let mut maps = Vec::new();
    let prefix = "../".repeat(
        entry
            .parent()
            .map_or(0, |parent| parent.components().count()),
    );
    for (path, original) in originals {
        if !matches!(
            original.extension().and_then(|ext| ext.to_str()),
            Some("tg" | "ts" | "tsx" | "mts" | "cts")
        ) {
            continue;
        }
        let direct_map = artifacts.get(&path.with_added_extension("map"));
        let interpolate = direct_map.is_some();
        let (generated, map) = if let Some(code) = direct_map {
            (path.clone(), SourceMap::from_json_string(code)?)
        } else if let Some(code) = artifacts.get(&path.with_extension("js.map")) {
            (
                path.with_extension("js"),
                SourceMap::from_json_string(code)?,
            )
        } else if original.extension().is_some_and(|ext| ext == "tg")
            && let Some(code) = artifacts.get(path)
            && let Some(map) = crate::emit::inline_map(code)?
        {
            (path.clone(), map)
        } else {
            // Bun executes TypeScript directly, so its stack already uses source coordinates.
            if original.extension().is_some_and(|ext| ext != "tg") {
                let source = original.strip_prefix(root)?;
                maps.push(json!({"generated": format!("{prefix}{}", super::slash(path)), "source": super::slash(source), "original": format!("{prefix}{}", super::slash(source)), "absolute": super::slash(original), "tokens": []}));
            }
            continue;
        };
        let original = original.strip_prefix(root)?;
        let tokens: Vec<_> = map
            .get_tokens()
            .map(|token| {
                [
                    token.get_dst_line(),
                    token.get_dst_col(),
                    token.get_src_line(),
                    token.get_src_col(),
                    u32::from(token.get_source_id() == Some(0)),
                ]
            })
            .collect();
        maps.push(json!({"generated": format!("{prefix}{}", super::slash(&generated)), "source": super::slash(original), "original": format!("{prefix}{}", super::slash(original)), "absolute": super::slash(&root.join(original)), "tokens": tokens, "interpolate": interpolate}));
    }
    Ok(format!(
        r#"function tangiFrames(error) {{
  const frames = [];
  if (typeof error?.stack !== 'string') return frames;
  const tangiLocations = new Map();
  const tangiOriginals = new Map();
  const stackKey = value => {{
    if (/^[A-Za-z]:[\\/]/.test(value)) return value.replaceAll('\\', '/');
    try {{
      const url = new URL(value);
      return url.protocol === 'file:' ? decodeURIComponent(url.pathname).replace(/^\/([A-Za-z]:\/)/, '$1') : url.href;
    }} catch {{ return value; }}
  }};
  const relativeURL = path => new URL(path.split('/').map(encodeURIComponent).join('/'), import.meta.url).href;
  for (const map of {maps}) {{
    tangiLocations.set(stackKey(relativeURL(map.generated)), map);
    if (!map.interpolate) tangiOriginals.set(stackKey(relativeURL(map.original)), map.source);
    tangiOriginals.set(map.absolute, map.source);
  }}
  for (const line of error.stack.split('\n').slice(1)) {{
    // V8/Bun `at name (url:line:column)` and browser `name@url:line:column`.
    const match = /(?:\(|@|\bat\s+(?:async\s+)?)((?:file:|https?:|\/|[A-Za-z]:[\\/]).*):(\d+):(\d+)\)?\s*$/.exec(line);
    if (!match) continue;
    const key = stackKey(match[1]);
    const row = Number(match[2]) - 1, column = Number(match[3]) - 1;
    if (row < 0 || column < 0) continue;
    const original = tangiOriginals.get(key);
    let location;
    if (original) location = `${{original}}:${{row + 1}}:${{column + 1}}`;
    else {{
      const map = tangiLocations.get(key);
      if (!map) continue;
      let low = 0, high = map.tokens.length;
      while (low < high) {{
        const middle = (low + high) >>> 1, token = map.tokens[middle];
        if (token[0] < row || (token[0] === row && token[1] <= column)) low = middle + 1;
        else high = middle;
      }}
      const token = map.tokens[low - 1];
      if (!token || token[0] !== row || !token[4]) continue;
      location = `${{map.source}}:${{token[2] + 1}}:${{token[3] + 1 + (map.interpolate ? column - token[1] : 0)}}`;
    }}
    if (frames.at(-1) !== location) frames.push(location);
  }}
  return frames;
}}
"#,
        maps = serde_json::to_string(&maps)?
    ))
}
