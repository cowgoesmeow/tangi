use std::path::Path;

use anyhow::{Context, Result};
use oxc_sourcemap::SourceMap;
use serde_json::json;

/// Embed only the emitted graph's Floe maps. Runtime stack paths are never read.
pub(super) fn mapper(
    artifacts: &std::collections::BTreeMap<std::path::PathBuf, String>,
    entry: &Path,
    root: &Path,
) -> Result<String> {
    let mut maps = Vec::new();
    let prefix = "../".repeat(
        entry
            .parent()
            .map_or(0, |parent| parent.components().count()),
    );
    for (path, code) in artifacts {
        let (generated, map) = if path.extension().is_some_and(|ext| ext == "map") {
            (path.with_extension(""), SourceMap::from_json_string(code)?)
        } else if let Some((_, data)) =
            code.rsplit_once("//# sourceMappingURL=data:application/json;")
        {
            if artifacts.contains_key(&path.with_extension("js.map")) {
                continue;
            }
            let encoded = data
                .split_once("base64,")
                .context("invalid test source map")?
                .1
                .split_whitespace()
                .next()
                .context("missing test source map")?;
            let bytes = base64_simd::STANDARD
                .decode_to_vec(encoded)
                .map_err(|_| anyhow::anyhow!("invalid test source map encoding"))?;
            (
                path.clone(),
                SourceMap::from_json_string(std::str::from_utf8(&bytes)?)?,
            )
        } else {
            continue;
        };
        let Some((source, _)) = map.get_source_and_content(0) else {
            continue;
        };
        if !source.ends_with(".fl") {
            continue;
        }
        let original = generated.with_extension("fl");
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
        maps.push(json!({"generated": format!("{prefix}{}", super::slash(&generated)), "source": super::slash(&original), "original": format!("{prefix}{}", super::slash(&original)), "absolute": super::slash(&root.join(original)), "tokens": tokens}));
    }
    Ok(format!(
        r#"const floeMaps = {maps};
const floeLocations = new Map();
const floeOriginals = new Map();
const stackKey = value => {{
  try {{ const url = new URL(value); return url.protocol === 'file:' ? decodeURIComponent(url.pathname) : url.href; }}
  catch {{ return value; }}
}};
for (const map of floeMaps) {{
  floeLocations.set(stackKey(new URL(map.generated, import.meta.url).href), map);
  floeOriginals.set(stackKey(new URL(map.original, import.meta.url).href), map.source);
  floeOriginals.set(map.absolute, map.source);
}}
function floeFrames(error) {{
  const frames = [];
  if (typeof error?.stack !== 'string') return frames;
  for (const line of error.stack.split('\n').slice(1)) {{
    // V8/Bun `at name (url:line:column)` and browser `name@url:line:column`.
    const match = /(?:\(|@|\bat\s+(?:async\s+)?)([^()]+):(\d+):(\d+)\)?\s*$/.exec(line);
    if (!match) continue;
    const key = stackKey(match[1]);
    const row = Number(match[2]) - 1, column = Number(match[3]) - 1;
    if (row < 0 || column < 0) continue;
    const original = floeOriginals.get(key);
    let location;
    if (original) location = `${{original}}:${{row + 1}}:${{column + 1}}`;
    else {{
      const map = floeLocations.get(key);
      if (!map) continue;
      let low = 0, high = map.tokens.length;
      while (low < high) {{
        const middle = (low + high) >>> 1, token = map.tokens[middle];
        if (token[0] < row || (token[0] === row && token[1] <= column)) low = middle + 1;
        else high = middle;
      }}
      const token = map.tokens[low - 1];
      if (!token || token[0] !== row || !token[4]) continue;
      location = `${{map.source}}:${{token[2] + 1}}:${{token[3] + 1}}`;
    }}
    if (frames.at(-1) !== location) frames.push(location);
  }}
  return frames;
}}
"#,
        maps = serde_json::to_string(&maps)?
    ))
}
