//! Search the same compiler registry used by hover and the release's bundled reference.
use serde_json::json;
use tangi_core::stdlib::StdlibRegistry;

const REFERENCE: &str = include_str!("../../../docs/llms.txt");

#[derive(clap::Args)]
pub(super) struct Options {
    /// A module, function or phrase, e.g. Promise.retry or "match expressions"
    #[arg(value_parser = clap::builder::NonEmptyStringValueParser::new())]
    query: String,
    /// Maximum results per page
    #[arg(long, default_value_t = 5, value_parser = clap::value_parser!(u8).range(1..=20))]
    limit: u8,
    /// Skip earlier matches
    #[arg(long, default_value_t = 0)]
    offset: usize,
    #[arg(long)]
    json: bool,
}

impl Options {
    pub(super) fn run(self) -> anyhow::Result<()> {
        let query = self.query.trim().to_ascii_lowercase();
        anyhow::ensure!(!query.is_empty(), "expected a non-empty search term");
        let registry = StdlibRegistry::new();
        let mut matches = registry
            .all_functions()
            .iter()
            .filter_map(|f| {
                let name = format!("{}.{}", f.module, f.name).to_ascii_lowercase();
                name.contains(&query)
                    .then(|| (name != query && !f.name.eq_ignore_ascii_case(&query), f))
            })
            .collect::<Vec<_>>();
        matches.sort_unstable_by_key(|(partial, f)| (*partial, f.module, f.name));
        let exact = matches.partition_point(|(partial, _)| !partial);
        let signature =
            |(_, f): &(bool, &tangi_core::stdlib::StdlibFn)| ("signature", f.to_string());
        let excerpts = REFERENCE.split("\n## ").skip(1).flat_map(|section| {
            let (title, body) = section.split_once('\n').unwrap_or_default();
            let heading = title.to_ascii_lowercase().contains(&query);
            let term = &query;
            body.split("\n\n")
                .map(str::trim)
                .filter(move |s| {
                    !s.is_empty() && (heading || s.to_ascii_lowercase().contains(term))
                })
                .map(move |s| {
                    let end = s.floor_char_boundary(1500);
                    let suffix = if end < s.len() { "…" } else { "" };
                    (title, format!("{}{suffix}", &s[..end]))
                })
        });
        let (first, rest) = matches.split_at(if exact == 0 { matches.len() } else { exact });
        let mut hits = first
            .iter()
            .map(signature)
            .chain(excerpts)
            .chain(rest.iter().map(signature))
            .skip(self.offset);
        let page: Vec<_> = hits.by_ref().take(usize::from(self.limit)).collect();
        let next = hits.next().map(|_| self.offset + page.len());
        if self.json {
            let results = page
                .iter()
                .map(|(section, text)| json!({"section": section, "text": text}))
                .collect::<Vec<_>>();
            println!(
                "{}",
                json!({"schema": 1, "compiler": env!("CARGO_PKG_VERSION"), "results": results, "next": next})
            );
        } else {
            for (section, text) in &page {
                println!("[{section}] {text}");
            }
            if page.is_empty() {
                println!("No matches");
            }
            if let Some(offset) = next {
                println!("More: --offset {offset}");
            }
        }
        Ok(())
    }
}
