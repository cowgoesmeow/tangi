#!/usr/bin/env bash
# Exercise the zero-diagnostic gate with the real compiler and tsc.
set -euo pipefail
root=$(cd "$(dirname "$0")/.." && pwd)
floe=$(realpath "${FLOE:-$root/target/ci/floe}")
project=$(mktemp -d)
trap 'rm -rf -- "$project"' EXIT
cd "$project"
mkdir scripts
cp "$root/scripts/"{typecheck-emitted.sh,strict-output.ts} scripts/
ln -s "$root/node_modules" node_modules
for app in store todo-app hono-api stream-chat; do
  mkdir -p "examples/$app/src"
  echo '{"compilerOptions":{"strict":true,"types":[],"skipLibCheck":true}}' > "examples/$app/tsconfig.json"
  echo 'export let value() -> number = { 1 }' > "examples/$app/src/main.fl"
done

expect_failure() {
  local status=0
  scripts/typecheck-emitted.sh "$floe" > log 2>&1 || status=$?
  if (( status == 0 )) || ! grep -Fq "$1" log; then
    cat log >&2
    echo "Expected rejection: $1" >&2
    exit 1
  fi
}

scripts/typecheck-emitted.sh "$floe"

# A handwritten consumer must resolve the temporary output, not a stale mirror.
echo 'import { value } from "./main"; const n: number = value();' > examples/store/src/consumer.ts
scripts/typecheck-emitted.sh "$floe"
echo 'import { value } from "./main"; const n: string = value();' > examples/store/src/consumer.ts
expect_failure 'TS2322'

# The application's exclude and explicit strictness opt-outs must not hide errors.
echo '{"compilerOptions":{"types":[],"strictNullChecks":false,"noImplicitAny":false},"exclude":["src",".floe"]}' > examples/store/tsconfig.json
echo 'const required: number = null;' > examples/store/src/consumer.ts
expect_failure 'TS2322'
echo 'export function identity(x) { return x }' > examples/store/src/consumer.ts
expect_failure 'TS7006'
# Give the SDK fixture the standard library that defines AsyncIterator<T>.
echo '{"compilerOptions":{"target":"ES2022","strict":true,"types":[],"skipLibCheck":true}}' > examples/store/tsconfig.json
rm examples/store/src/consumer.ts

# Local TS does not implicitly catch: awaiting Promise<T> cannot feed Result.mapErr.
cat > examples/store/src/sdk.ts <<'TS'
export type Feed<T> = AsyncIterator<T>;
export async function readNext<T>(feed: Feed<T>): Promise<T> {
  const item = await feed.next();
  if (item.done) throw new Error("EOF");
  return item.value;
}
TS
cat > examples/store/src/chat.fl <<'FLOE'
import { Feed, readNext } from "./sdk"
type Delta = { text: string }
let message(error: Error) -> string = { error.message }
let text(delta: Delta) -> string = { delta.text }
export async let advance(feed: Feed<Delta>) -> Result<string, string> = {
    let delta = readNext(feed) |> Promise.await |> Result.mapErr(message)?
    Ok(text(delta))
}
FLOE
expect_failure 'argument 1 to `Result.mapErr`'
rm examples/store/src/{sdk.ts,chat.fl}

# A config cannot turn off checking for the generated bodies.
echo '{"compilerOptions":{"types":[],"skipLibCheck":true,"noUnusedParameters":true,"noCheck":true},"exclude":[".floe"]}' > examples/store/tsconfig.json
echo 'export let value(unused: number) -> number = { 1 }' > examples/store/src/main.fl
expect_failure 'TS6133'

# A compiler error or configuration error cannot be interpreted as clean TS.
echo 'export let wrong() -> boolean = { 1 == "hello" }' > examples/store/src/main.fl
expect_failure 'E008'
echo 'export let value() -> number = { 1 }' > examples/store/src/main.fl
echo '{"compilerOptions":{"badOption":true}}' > examples/store/tsconfig.json
expect_failure "could not parse the project's tsconfig"
rm examples/store/src/main.fl
expect_failure 'no Floe inputs'
echo 'PASS: generated TypeScript, build and configuration failures rejected'
