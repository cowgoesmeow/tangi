---
title: Build a roster that two apps can use
description: Give an editor a precise return type, keep tokens out of published data and send updates without losing a newer edit.
---

A dispatcher can open either a mobile crew or a fixed post. The mobile screen shows travel time. The fixed screen shows capacity. A shared lookup used to give both screens a union, so even the mobile screen checked which kind it got back. Worse, an exception during refresh could leave the old roster on display looking current.

Create `roster.tg` in an empty directory and append each Tangi block below. You'll call it from TypeScript at the end. [Install the compiler and Bun](/start/) first.

## Give each screen the result it asked for

```tg
export type Team = "mobile" | "entrance" | "hall"
export struct Mobile { minutesAway: number }
export struct Fixed { seats: number }

export fn emptyRoster(team: "mobile"): Mobile;
export fn emptyRoster(team: "entrance" | "hall"): Fixed;
export fn emptyRoster(team) {
    match team {
        "mobile" -> Mobile { minutesAway: 15 },
        "entrance" | "hall" -> Fixed { seats: 4 },
    }
}
```

The literal `emptyRoster("mobile")` lets the caller read `minutesAway` immediately. A selection from a menu still has type `Team`. Its caller has to handle both shapes. That's the useful distinction: a literal proves which branch runs, a variable might not.

Try returning `Fixed { seats: 4 }` in the mobile arm. Both records are legitimate results somewhere in this function, but only `Mobile` meets the promise you made to a mobile caller. The signatures declare the choices; the match implements them. Keep the signatures and body together, with the same visibility. If a shift’s start time can change the result for the very same input, use an ordinary union return instead.

## Let the list decide what's allowed

The dispatcher can start on a preferred screen when the saved team list is empty. If a fourth name slips into the fallback, the UI would navigate to a screen it doesn't have. Let the list choose the type, then check the fallback against it:

```tg
export fn firstTeam<T = Team>(teams: Array<T>, fallback: NoInfer<T>): T {
    Array.head(teams) |> Option.unwrapOr(fallback)
}

export const openingTeam = firstTeam(Type.values<Team>(), "entrance")
```

Try replacing `"entrance"` in the call with `"warehouse"`. Without `NoInfer` the second argument could broaden the choice. Here it gets checked only after the compiler has inferred `T` from the list. The default `Team` applies when inference has no answer; it never replaces a more specific list type.

## Read a roster saved by another app

The mobile app stores one list. The desktop app stores groups. A newer desktop client also saves a `members` count for its preview. Checking for a `members` key would send that file down the mobile path and read `.length` on a number. Match the layout tag before reading its payload.

```tg
export type Saved =
    { layout: "flat", members: Array<string> }
    | { layout: "grouped", groups: Array<Array<string>> }

export fn headcount(saved: Saved): number {
    match saved {
        { layout: "flat", members } -> members.length,
        { layout: "grouped", groups } -> {
            let total = 0
            for group in groups {
                total = total + group.length
            }
            total
        },
    }
}

export fn markReviewed(saved: Saved) { { ...saved, reviewed: true } }
```

This assumes an already checked `Saved`. A field name alone doesn't prove that a JSON array contains strings. [Validate the file first](/tutorials/dispatch/#decode-once). The spread keeps extra enumerable data, such as a newer app's map coordinates. Use a projection instead when that data must not leave the service.

## Count requests without changing the call

The desktop app sometimes supplies a page limit. Its data source distinguishes an omitted limit from a supplied second argument. A wrapper that always passes `limit` would silently turn one argument into two.

```tg
export fn track<Args: Array<unknown>, T>(
    request: (...Args) -> Promise<T>,
    started: () -> (),
): (...Args) -> Promise<T> {
    (...args: Args) => {
        started()
        request(...args)
    }
}
```

`Args` stands for the entire argument list, including optional positions. Returning the original promise lets two screens recognize the same in-flight request. Avoid an `async` wrapper here: it would make a different promise. For an operation you own, `limit: Option<number> = None` allows omission; `limit: Option<number>` requires an argument even when that argument is `None`.

## Keep a token out of the roster

```tg
export struct Dispatch {
    team: Team,
    token: Secret<string>,
    sentAt: number,
}

export struct Notice { team: Team, sentAt: number }

export fn prepare(team: Team, raw: string): Dispatch {
    Dispatch { team, token: Secret.wrap(raw), sentAt: Date.now() }
}

export fn announce(job: Dispatch): Notice { Notice { ...job } }
export fn authorization(job: Dispatch): string { Secret.reveal(job.token) }
```

The request adapter needs the original token. The message board should never receive it. A narrower TypeScript annotation would still leave `token` on the object. Constructing `Notice` copies only its declared fields. Add a private note to `Dispatch` later and you won't have to remember another exclusion.

The wrapper helps if someone accidentally logs the original object: ordinary JSON and supported inspection views show `[REDACTED]`. It isn't encryption. Code that can reveal a token can leak it. A plain `#[sensitive]` field only changes supported diagnostic and debug presentation; it doesn't intercept `JSON.stringify`. Edits and before/after history are data, too. Don't send them to a client as a shortcut for building a public view.

## Recover from one failure, not every failure

```tg
export fn showFailure(error: unknown): string {
    match error {
        is Error -> error.message,
        is string -> error,
        _ -> "Refresh failed",
    }
}

export fn trySeat(read: () -> number): number {
    try {
        read()
    } catch (error: RangeError) {
        0
    }
}
```

Here the caller has agreed that an out-of-range seat means no capacity. A broken connection doesn't mean zero seats. The typed catch lets the original failure escape, including non-Error values. Put specific subclasses before their base class and put cleanup in `finally`. For async work, await the promise **inside** the protected region; returning a pending promise doesn't catch a later rejection.

Use `value is string` to branch on runtime identity. An erased interface can't tell you whether a response has every field. [Decode external records](/tutorials/boundaries/) instead. A declared predicate must justify the false case too: a nonempty string check can't promise that a rejected value isn't a string.

## Make changes visible in review

Suppose a teammate removes `: number` from `trySeat`. It still works today, but changing the fallback to a string tomorrow could silently change every caller's API. The default W012 warning flags that missing public contract. Run `tangi check roster.tg --fix --dry-run` to preview the inferred return, then `tangi check roster.tg --fix` to insert it. If the type would need an inaccessible name, write the intended public signature yourself. The two signatures above `emptyRoster` already specify its public results.

W013 asks a different question: does a known throwing path reach a call where nobody owns recovery? Catch failures you can repair, or expose them deliberately. A quiet checker does not mean an arbitrary JavaScript callback can't throw. For a test that intentionally lets the test runner catch a failure, put `// tangi-lint-next-line: W013=allow` immediately above that call. To make missing public returns fail CI, set `"lints": { "missing-public-return": "deny" }` in `tangi.jsonc`.

## Try it from another language

Run `tangi build roster.tg`. Save this as `try.ts` and run `bun try.ts`. Change `minutesAway` to `seats` in the first assertion to see the editor catch a wrong assumption.

```ts
import assert from "node:assert/strict";
import {
  emptyRoster,
  headcount,
  markReviewed,
  track,
  firstTeam,
  prepare,
  announce,
  authorization,
  showFailure,
  trySeat,
} from "./.tangi/roster.ts";

assert.equal(emptyRoster("mobile").minutesAway, 15);
assert.equal(emptyRoster("hall").seats, 4);
assert.equal(headcount({ layout: "flat", members: ["A", "B"] }), 2);
const saved = {
  layout: "grouped" as const,
  groups: [["A", "B"], ["C"]],
  members: 3,
  mapRevision: 7,
};
assert.equal(headcount(saved), 3);
assert.deepEqual(markReviewed(saved), { ...saved, reviewed: true });
assert.equal("reviewed" in saved, false);
const pending = Promise.resolve(saved);
const arities: number[] = [];
let starts = 0;
const load = track(
  function (_team: string, _limit?: number) {
    arities.push(arguments.length);
    return pending;
  },
  () => {
    starts++;
  },
);
assert.equal(load("hall"), pending);
assert.equal(load("hall", 20), pending);
assert.equal(starts, 2);
assert.deepEqual(arities, [1, 2]);
assert.equal(firstTeam<string>([], "hall"), "hall");
assert.equal(firstTeam(["mobile"], "hall"), "mobile");
const job = prepare("entrance", "demo-token");
assert.equal(authorization(job), "demo-token");
assert.deepEqual(announce(job), { team: "entrance", sentAt: job.sentAt });
assert.equal(JSON.stringify(job).includes("demo-token"), false);
assert.equal(showFailure(new Error("Offline")), "Offline");
assert.equal(showFailure(42), "Refresh failed");
assert.equal(
  trySeat(() => {
    throw new RangeError();
  }),
  0,
);
const offline = new Error("Offline");
assert.throws(
  () =>
    trySeat(() => {
      throw offline;
    }),
  (error) => error === offline,
);
console.log("Roster ready");
```

## When a record needs a prototype

A JavaScript widget may call `reader.label()` itself. A regular `impl` gives Tangi callers a function, but it doesn't install a method on a record. Give the widget an actual instance. Put the contract on the struct, even when today's requirements are all methods:

```tg
export type Labelled = { label: () -> string }

#[class]
#[satisfies(Labelled)]
export struct Station { name: string }

impl Station {
    fn label(self): string { self.name }
}

export fn entrance(): Station { Station { name: "North" } }
```

If the widget later requires a `zone` field, the declaration is where you'll see the missing requirement. Multiple contracts can share one method. Keep field types explicit. For context-typed methods, name the arguments and let the contract supply their types so drift shows up at the implementation.

Use `private` on class fields for JavaScript private storage. An unexported record field still exists on the object. For a native base such as `Error`, put `#[class(Error)]` on the struct and map fields explicitly in `fn constructor(message: string) { super(message) }` inside the impl. Don't read `self` before base initialization. Use `new` for foreign constructors. Call a Tangi class with an explicit constructor as `DispatchError("OFFLINE", "Lost contact")`; [see the error crossing a JavaScript boundary](/tutorials/dispatch/#run-the-whole-request).

Next: [publish a coherent package and choose what happens to concurrent edits](/tutorials/updates/).
