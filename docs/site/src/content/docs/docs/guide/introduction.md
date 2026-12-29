---
title: Introduction
---

:::caution[Experimental]
Tangi is pre-1.0 and under active development. Expect bugs, rough edges, and breaking changes to the syntax, compiler output, and public APIs between releases. It is not yet recommended for production use. Pin your version and check the [changelog](https://github.com/cowgoesmeow/tangi/blob/main/CHANGELOG.md) before upgrading.
:::

Tangi is a programming language that compiles to TypeScript. It's designed for TypeScript and React developers who want stronger guarantees without leaving their ecosystem.

## Why Tangi?

TypeScript permits `any` and unchecked type assertions. Tangi favors explicit
handling of absence, nullable data and failure:

- **Pipes** (`|>`) for readable data transformations
- **Pattern matching** (`match`) with exhaustiveness checking
- **Result/Option** for failures and undefined-only absence
- **No `any`** - use `unknown` and narrow
- **Nullable data** uses `T | null`; `Some(null)` is present, not `None`
- **No classes** - use functions and records

## What does it look like?

```tangi
import { useState } from "react"

struct Todo {
  id: string,
  text: string,
  done: boolean,
}

export fn App(): JSX.Element {
  const (todos, setTodos) = useState<Array<Todo>>([])

  const completedCount = todos
    |> filter(.done)
    |> length

  <div>
    <h1>Todos ({completedCount} done)</h1>
  </div>
}
```

This compiles to clean, readable TypeScript:

```typescript
import type { JSX } from "react";

import { useState } from "react";

type Todo = {
  id: string;
  text: string;
  done: boolean;
};

export function App(): JSX.Element {
  const [todos, setTodos] = useState<Todo[]>([]);

  let completedCount = length(filter(todos, (t) => t.done));

  return <div>
    <h1>Todos ({completedCount} done)</h1>
  </div>;
}
```

## Design Philosophy

1. **Familiar syntax** - readable by TypeScript developers, not a new paradigm to learn
2. **Full TypeScript interop** - import TS into Tangi and Tangi into TS. Types, functions, and React components work both ways.
3. **Strictness is a feature** - no any or exceptions; handle absence and null explicitly.

## How Tangi Compares

### vs Gleam

| | Gleam | Tangi |
|---|---|---|
| **Target** | Erlang/JS | TypeScript |
| **Ecosystem** | Hex/npm | npm |
| **JSX** | No | Yes |
| **React** | No | First-class |
| **Syntax** | ML-family | TS-family |
| **Pipes** | Yes | Yes |
| **Pattern matching** | Yes | Yes |
| **Adoption** | Hex + npm | npm |

Tangi borrows Gleam's ideas (pipes, Result, strict type safety) but targets the TypeScript/React ecosystem.

### vs Elm

| | Elm | Tangi |
|---|---|---|
| **Target** | JavaScript | TypeScript |
| **Architecture** | TEA required | Any React pattern |
| **npm interop** | Ports (indirect) | Direct imports |
| **Learning curve** | ML-family syntax | TS-family syntax |
| **JSX** | No (virtual DOM DSL) | Yes |
| **Community** | Small | TS/React ecosystem |

Tangi does not enforce an architecture pattern. You choose how to structure your code.

### vs ReScript

| | ReScript | Tangi |
|---|---|---|
| **Target** | JavaScript | TypeScript |
| **Syntax** | OCaml-inspired | TS-inspired |
| **JSX** | Custom (`@react.component`) | Standard JSX |
| **npm interop** | Bindings required | Direct imports |
| **Output** | JavaScript | TypeScript |

Tangi's output is TypeScript, not JavaScript. The output itself is type-safe and can be checked by `tsc`.
