---
title: Language Tour
sidebar:
  order: 1
---

## Basics

```tangi
const name = "Alice"

fn greet(name: string): string {
    `Hello, ${name}!`
}

fn identity<T>(x: T): T { x }
```

## Pipes

```tangi
const result = [1, 2, 3, 4, 5]
    |> filter((n) => n > 2)
    |> map((n) => n * 10)
    |> sort

users |> filter(.active) |> map(.name) |> sortWith(compareName)

5 |> add(3, _)              // add(3, 5)
const addTen = add(10, _)   // partial application
```

## Pattern Matching

```tangi
const label = match status {
    200..299 -> "success",
    404 -> "not found",
    _ -> "unknown",
}

match route {
    Home -> <HomePage />,
    Profile(id) -> <ProfilePage id={id} />,
    NotFound -> <NotFoundPage />,
}
```

## Types

```tangi
struct User { id: string, name: string, email: string }

enum Shape { Circle { radius: number }, Rectangle { width: number, height: number }, }

const u = User { id: "1", name: "Alice", email: "a@t.com" }
const updated = User { ...u, name: "Bob" }
enum UserId { UserId(string), }   // newtype
```

## Error Handling

```tangi
fn loadProfile(id: string): Result<Profile, Error> {
    const user = fetchUser(id)?       // ? returns Err early
    const posts = fetchPosts(user.id)?

    Ok(Profile(user, posts))
}

match user.nickname {
    Some(nick) -> nick,   // Option<T> models undefined-only absence
    None -> user.name,
}
```

## Impl Blocks & Traits

```tangi
impl Array<Todo> {
    export fn remaining(self): number {
        self |> filter(.done == false) |> length
    }
}

trait Display { fn display(self): string }
impl Display for User {
    fn display(self): string { `${self.name} (${self.email})` }
}
```

## JSX

```tangi
export fn Counter(): JSX.Element {
    const (count, setCount) = useState(0)

    <div>
        <h1>{`Count: ${count}`}</h1>
        <button onClick={() => setCount(count + 1)}>+</button>
    </div>
}
```

## Imports & Async

```tangi
import { Todo } from "./types"
import { parseYaml } from "yaml-lib"           // untrusted by default
const data = parseYaml(input)?              // auto-wrapped in Result, ? unwraps
import trusted { useState } from "react"    // trusted = direct call, no wrapping
import { for Array } from "./helpers"       // import impl-block extensions

fn fetchUser(id: string): Promise<Result<User, Error>> {
    const response = Http.get(`/api/users/${id}`) |> Promise.await?
    const user = response |> Http.json |> Promise.await?

    Ok(user)
}
```

## Tests

```tangi
fn add(a: number, b: number): number { a + b }

test "addition" {
    assert add(1, 2) == 3
    assert add(-1, 1) == 0
}
```

## Placeholders

```tangi
fn processPayment(order: Order): Result<Receipt, Error> { todo }
match direction { "north" -> go(0, 1), _ -> unreachable }
```
