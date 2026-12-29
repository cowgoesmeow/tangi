#[path = "fixtures/packed_monorepo/harness.rs"]
mod harness;

const SDK: &str = r#"
export interface Row { name: string; score: number }
export function transform<T, U>(values: T[], options: { map: (value: T) => U }): U[] {
  return values.map(options.map);
}
export function apply<T, U>(callback: (value: T) => U, value: T): U { return callback(value); }
export function summarize(options: { row: Row; render: (row: Row) => string }): string {
  return options.render(options.row);
}
"#;

#[test]
fn packed_object_callbacks_and_argument_dependencies_keep_contextual_types() {
    harness::verify_packed_domain(
        SDK,
        r#"
import trusted { transform, apply, summarize } from "@qualification/sdk"
export fn lengths(values: Array<string>) {
    transform(values, { map: (value) => value.length })
}
export fn size(value: string) { apply((entry) => entry.length, value) }
export fn summary(name: string) {
    summarize({ row: { name, score: 42 }, render: (row) => row.name })
}
"#,
        r#"
import { lengths, size, summary } from '@app/domain';
const result: number[] = lengths(['Ada', 'Lin']);
const count: number = size('Tangi');
const label: string = summary('Ada');
if (result.join(',') !== '3,3' || count !== 5 || label !== 'Ada') throw Error('contextual interop');
if (false) {
  // @ts-expect-error a nested SDK callback must not erase the exported output
  const wrong: string[] = lengths(['Ada']);
  // @ts-expect-error callback-before-value inference must retain its result
  const wrongSize: string = size('Ada');
  // @ts-expect-error contextual object results remain string
  const wrongSummary: number = summary('Ada');
  // @ts-expect-error foreign generics cannot widen an explicitly typed Tangi input
  lengths([42]);
}
"#,
    );
}

#[test]
fn contextual_foreign_object_callbacks_reject_unknown_fields_before_emitting() {
    let root = tempfile::tempdir_in(env!("CARGO_MANIFEST_DIR")).unwrap();
    let sdk = root.path().join("sdk");
    let domain = root.path().join("domain");
    harness::package(&sdk, "@qualification/sdk", false);
    harness::package(&domain, "@app/domain", true);
    std::fs::write(sdk.join("src/index.ts"), SDK).unwrap();
    harness::tsc(&sdk, "src/index.ts", true);
    let archive = harness::pack(&sdk);
    harness::install(&archive, &domain, "@qualification/sdk");
    std::fs::write(
        domain.join("src/index.tg"),
        r#"
import trusted { summarize } from "@qualification/sdk"
export fn invalid() {
    summarize({ row: { name: "Ada", score: 42 }, render: (row) => row.missing })
}
"#,
    )
    .unwrap();
    let output = harness::tangi(&domain, &["build"]);
    let diagnostics = String::from_utf8_lossy(&output.stderr);
    assert!(
        !output.status.success() && diagnostics.contains("missing"),
        "{diagnostics}"
    );
    assert!(!domain.join("dist/index.js").exists());
    assert!(!domain.join("dist/index.d.ts").exists());
}
