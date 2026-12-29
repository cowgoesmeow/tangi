use super::*;

#[test]
fn scoped_newtypes_and_union_type_arguments_keep_strict_consumer_contracts() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    fs::write(root.join("package.json"), r#"{"type":"commonjs"}"#).unwrap();
    fs::write(root.join("sdk.ts"), "export function state<T>(value: T): [T, (next: T) => void] { return [value, (_next: T) => {}]; }\n").unwrap();
    fs::write(
        root.join("types.tg"),
        r#"
export enum ProductId { ProductId(number), }
export enum OrderId { OrderId(number), }
export enum SortOrder { Rating, Recent, }
export enum NetworkError { RequestFailed { message: string }, Offline, }
export enum ApiError { Network(NetworkError), Missing, }
"#,
    )
    .unwrap();
    fs::write(
        root.join("main.tg"),
        r#"
import { ProductId, OrderId, SortOrder, NetworkError, ApiError } from "./types"
import trusted { state } from "./sdk"
export fn product(): ProductId { ProductId(Math.floor(2.5)) }
export fn order(): OrderId { OrderId(Math.floor(3.5)) }
export fn error(): ApiError { ApiError.Network(NetworkError.RequestFailed(message: "offline")) }
export fn change(): SortOrder {
    const (value, setValue) = state<SortOrder>(Rating)
    setValue(Recent)
    value
}
"#,
    )
    .unwrap();
    for file in ["types.tg", "main.tg"] {
        compile(root, file);
    }
    let driver = r#"
import { product, order, error, change } from './main';
import type { ProductId, OrderId, SortOrder } from './types';
const p: ProductId = product();
const o: OrderId = order();
const s: SortOrder = change();
console.log(JSON.stringify([p, o, s, error()]));
"#;
    let expected = r#"[{"__tag":"ProductId","value":2},{"__tag":"OrderId","value":3},{"__tag":"Rating"},{"__tag":"Network","value":{"__tag":"RequestFailed","message":"offline"}}]"#;
    assert_eq!(run_checked(root, driver).trim(), expected);
    let output = Command::new("bun")
        .current_dir(root)
        .arg("driver.ts")
        .output()
        .unwrap();
    assert_eq!(success(output).trim(), expected);
}
