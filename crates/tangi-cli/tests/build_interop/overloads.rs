use super::*;

#[test]
fn imported_union_overloads_keep_producer_dispatch_for_calls_and_pipes() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    fs::write(root.join("package.json"), r#"{"type":"commonjs"}"#).unwrap();
    fs::write(
        root.join("left.tg"),
        r#"
export enum Left { Ready(number), Waiting, }
impl Left {
    export fn describe(self): number { match self { Ready(n) -> n + 10, Waiting -> 0 } }
}
"#,
    )
    .unwrap();
    fs::write(
        root.join("right.tg"),
        r#"
export enum Right { Text(string), Empty, }
impl Right {
    export fn describe(self): string { match self { Text(s) -> `right:${s}`, Empty -> "empty" } }
}
"#,
    )
    .unwrap();
    fs::write(
        root.join("main.tg"),
        r#"
import { Left } from "./left"
import { Right } from "./right"
export fn directLeft(): number { Left.describe(Ready(1)) }
export fn directRight(): string { Right.describe(Text("x")) }
export fn pipeLeft(): number { Ready(2) |> describe }
export fn pipeRight(): string { Text("y") |> describe }
export fn stageLeft(): number { Ready(3) |> describe() }
export fn stageRight(): string { Text("z") |> describe() }
export fn qualifiedLeft(): number { Ready(4) |> Left.describe }
export fn qualifiedRight(): string { Text("q") |> Right.describe() }
"#,
    )
    .unwrap();
    fs::write(
        root.join("overlapping.tg"),
        r#"
import { Left, for Left } from "./left"
import { Right, for Right } from "./right"
export fn overlapLeft(): number { Ready(5) |> Left.describe }
export fn overlapRight(): string { Right.describe(Text("overlap")) }
"#,
    )
    .unwrap();
    for file in ["left.tg", "right.tg", "main.tg", "overlapping.tg"] {
        compile(root, file);
    }
    let driver = r#"
import { directLeft, directRight, pipeLeft, pipeRight, stageLeft, stageRight, qualifiedLeft, qualifiedRight } from './main';
import { overlapLeft, overlapRight } from './overlapping';
const left: number[] = [directLeft(), pipeLeft(), stageLeft(), qualifiedLeft(), overlapLeft()];
const right: string[] = [directRight(), pipeRight(), stageRight(), qualifiedRight(), overlapRight()];
console.log(JSON.stringify([left, right]));
"#;
    assert_eq!(
        run_checked(root, driver).trim(),
        r#"[[11,12,13,14,15],["right:x","right:y","right:z","right:q","right:overlap"]]"#
    );
    let bun = Command::new("bun")
        .current_dir(root)
        .arg("driver.ts")
        .output()
        .unwrap();
    assert_eq!(
        success(bun).trim(),
        r#"[[11,12,13,14,15],["right:x","right:y","right:z","right:q","right:overlap"]]"#
    );
}
