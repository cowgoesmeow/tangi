use super::*;

#[test]
fn imported_union_overloads_keep_producer_dispatch_for_calls_and_pipes() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    fs::write(root.join("package.json"), r#"{"type":"commonjs"}"#).unwrap();
    fs::write(
        root.join("left.fl"),
        r#"
export type Left = Ready(number) | Waiting
for Left {
    export let describe(self) -> number = { match self { Ready(n) -> n + 10, Waiting -> 0 } }
}
"#,
    )
    .unwrap();
    fs::write(root.join("right.fl"), r#"
export type Right = Text(string) | Empty
for Right {
    export let describe(self) -> string = { match self { Text(s) -> `right:${s}`, Empty -> "empty" } }
}
"#).unwrap();
    fs::write(
        root.join("main.fl"),
        r#"
import { Left } from "./left"
import { Right } from "./right"
export let directLeft() -> number = { describe(Ready(1)) }
export let directRight() -> string = { describe(Text("x")) }
export let pipeLeft() -> number = { Ready(2) |> describe }
export let pipeRight() -> string = { Text("y") |> describe }
export let stageLeft() -> number = { Ready(3) |> describe() }
export let stageRight() -> string = { Text("z") |> describe() }
export let qualifiedLeft() -> number = { Ready(4) |> Left.describe }
export let qualifiedRight() -> string = { Text("q") |> Right.describe() }
"#,
    )
    .unwrap();
    fs::write(
        root.join("overlapping.fl"),
        r#"
import { Left, for Left } from "./left"
import { Right, for Right } from "./right"
export let overlapLeft() -> number = { Ready(5) |> Left.describe }
export let overlapRight() -> string = { describe(Text("overlap")) }
"#,
    )
    .unwrap();
    for file in ["left.fl", "right.fl", "main.fl", "overlapping.fl"] {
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
