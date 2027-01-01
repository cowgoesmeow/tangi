---
title: Edit a delivery without losing data
description: Build a dispatch queue with Tangi 0.51. Validate the package count, protect the address, save just the edits and send a smaller view to a driver.
---

A dispatcher has two tabs open. In one, she changes a delivery from two parcels to three. Meanwhile a colleague changes the route in the other tab. If the first tab saves the whole form, it quietly puts the delivery back on the old route.

Let's make three decisions explicit: **which values can enter the form, which edits it can save, and which fields can leave the service**. You'll be able to try both edits in a single process, without running a database.

Use an empty directory with [Tangi and Bun](/start/). Append the Tangi blocks in order to `dispatch.tg`. The TypeScript at the end goes in `try.ts` beside it.

## Catch a mix-up at the counter

A route and a delivery both have numeric IDs. Put them in the wrong order and a perfectly valid database query can update the wrong row. Brands let the checker distinguish them without wrapping every number in an object.

```tg
export brand DeliveryId = number
export brand RouteId = number

#[validate((n) => n > 0, code: "empty", message: "Enter at least one parcel")]
#[validate((n) => n % 1 == 0, code: "fraction", message: "Count whole parcels")]
export brand Parcels = number

export fn singleParcel(): Parcels { Parcels.literal(1) }
```

`DeliveryId(17)` is a delivery ID immediately. `Parcels(1.5)` is a failed `Result`: the UI can highlight the field and show “Count whole parcels”. For `-1.5` only the first check fails visibly. Swap the attributes if the other message would be more useful. A fixed default like `Parcels.literal(1)` can be checked at compile time. Try changing it to `0`, then restore it. Never use `.literal()` to bypass validation of a request.

If only one module should mint an ID, put `#[opaque]` on the brand and export a function that makes it after a lookup. An ordinary brand prevents a mix-up, but it doesn't prove that a row exists. A check that returns `Result<(), E>` keeps your own error type. An async validator makes the constructor async; [await its result before using `?`](/language/chains/). Put changing facts like van availability in the booking operation so you don't mistake yesterday's check for a reservation.

## Give the form a narrow job

The counter can edit the count and the driver's note. It cannot change the route, even if a stale browser sends one. Keep the edit policy beside the data it protects.

```tg
#[derive(Eq, Patch)]
#[patch(only: [parcels, note])]
export struct Delivery {
    id: DeliveryId,
    route: RouteId,
    parcels: Parcels = singleParcel(),
    note: Option<string> = None,
    #[sensitive] address: string,
    priority: number = 0,
    arrival: number,
}

export fn removeNote(saved: Delivery): Delivery {
    saved.patch({ note: None })
}
```

`Delivery.Input` is what the caller supplies. `Delivery` is what the driver receives **after** defaults run. Omission gives us one parcel; an explicit priority of zero stays zero. [Defaults can also read earlier fields](/language/data/#let-the-buyer-override-a-sensible-default).

When a widget returns an optional value, `FieldMutation.fromOption(value, onNone: FieldMutation.clear())` makes absence mean clear. Choose `onNone: FieldMutation.unchanged()` when absence means the widget was untouched. A present value becomes `Assign(value)`. The explicit field-mutation tags are `Assign`, `Clear` and `Unchanged`; ordinary sparse patch literals below need no wrapper.

An empty `Mutation<Delivery>` means “keep what is there”. An own `note: None` removes the note; omitting `note` preserves it. Null is an assignment only when the field accepts null. Try clearing `parcels`: the checker rejects it because every delivery needs a count. The patch allowlist is not authorization; the server must still check that the dispatcher may edit this particular delivery.

## Replay the edit against the latest route

Build a sparse mutation from the draft and the **original**, then apply it to the **latest** copy. A mutation expresses intent; a diff records before-and-after history. They are not interchangeable. Comparing the draft directly to the latest copy would treat someone else's edit as something to undo.

```tg
export fn save(original: Delivery, draft: Delivery, latest: Delivery): Delivery {
    const edits = Delivery.diff(original, draft)
    const mutation = Changes.forward(edits)
    latest.patch(mutation)
}

export fn dirty(original: Delivery, draft: Delivery): boolean {
    !original.eq(draft)
}
```

`Eq` compares the whole delivery, while `Patch` only tracks the allowed fields. They answer different questions. A route change makes `dirty` true even though the counter cannot save it. A patch with no effective changes returns the same object, so a UI can use `==` to skip a redraw. Two independently loaded copies can be `.eq()` without being `==`.

This works for edits to different fields. If both people changed the count, the last patch wins. When that isn't acceptable, have the server reject a stale revision and show the conflict instead.

To show an audit entry, use `Delivery.diff(original, draft)`: each changed field carries `{ before, after }`. Do not pass that history to `patch`. `latest.patchWithChanges(mutation)` returns `{ value, changes }`, recording the actual effect on the latest data. Unchanged fields contribute no history entry.

## Send a mutation over the wire

Use the default `Codec.derive<Mutation<Delivery>>()` when both sides support tagged operations. For an existing API that sends ordinary field values, use `Codec.derive<Mutation<Delivery>>(format: "plain")`. Both follow the record’s patch policy. Decode first, check authorization and the revision, then save the `value` and `changes` from `patchWithChanges`.

Omission and clearing must remain distinguishable in your transport. In memory an own optional field with `None` clears it; plain JSON serialization drops undefined object properties. The plain mutation codec uses an omitted key for unchanged and null to clear a nonnullable optional field: `{ "note": null }` clears the note, while `{}` preserves it. A required nullable field instead treats null as assignment. Plain mode rejects `Option<T | null>` because those two meanings would collide; use the default tagged mutation codec for that shape. Test an assign, a clear and an empty edit end to end.

## Keep an address out of the pickup board

A support engineer needs to see which route was selected, but a public pickup board only needs the ID and count. Logging and publishing need different safeguards.

```tg
export struct Pickup { id: DeliveryId, parcels: Parcels }

export fn forBoard(saved: Delivery): Pickup {
    const checked = Debug.inspect(saved)
    Pickup { ...checked }
}

export fn dispatchOrder(rows: Array<Delivery>): Array<Delivery> {
    Array.sortWith(rows, [Compare.desc((row) => row.priority), Compare.asc((row) => row.arrival)])
}
```

`Debug.inspect` shows the source location, hides the address and returns the original delivery. It does **not** make `JSON.stringify(saved)` safe. `Pickup { ...checked }` creates a new object with only two keys. An anonymous `{ ...checked }` would copy the address too. Projection is shallow: if you include an entire nested customer, you include its fields. Give that customer its own public view first.

The queue puts urgent deliveries first. Within a priority, earlier arrivals go first; exact ties keep their input order. The original list remains available to the history tab. [Try the ordering on its own](/language/data/#put-urgent-orders-first).

## Run the two tabs side by side

```ts
import {
  Delivery,
  DeliveryId,
  RouteId,
  Parcels,
  save,
  dirty,
  removeNote,
  forBoard,
  dispatchOrder,
} from "./.tangi/dispatch.ts";
import assert from "node:assert/strict";

const input: Delivery.Input = {
  id: DeliveryId(17),
  route: RouteId(8),
  address: "12 Lake Lane",
  arrival: 9,
  note: "Ring twice",
};
const original = Delivery(input);
assert.equal(original.parcels, 1);
assert.equal(dirty(original, Delivery(input)), false);
assert.notEqual(original, Delivery(input));

const invalid = Parcels(1.5);
if (invalid.ok) throw Error("A fractional count slipped through");
assert.equal(invalid.error.code, "fraction");
const count = Parcels(3);
if (!count.ok) throw Error(count.error.message);
const draft = Delivery({ ...original, parcels: count.value });
const latest = Delivery({ ...original, route: RouteId(12) });
const saved = save(original, draft, latest);
assert.equal(saved.route, 12);
assert.equal(saved.note, "Ring twice");
assert.equal(save(original, draft, saved), saved);
assert.equal(Object.hasOwn(removeNote(saved), "note"), false);
assert.deepEqual(forBoard(saved), { id: 17, parcels: 3 });

const urgent = Delivery({ ...input, id: DeliveryId(18), priority: 2, arrival: 10 });
const early = Delivery({ ...input, id: DeliveryId(19), arrival: 6 });
const rows = [saved, urgent, early];
assert.deepEqual(
  dispatchOrder(rows).map((row) => row.id),
  [18, 19, 17],
);
assert.deepEqual(
  rows.map((row) => row.id),
  [17, 18, 19],
);
console.log("Three parcels, route 12, no address on the board.");
```

```sh
tangi check dispatch.tg
tangi expand dispatch.tg --symbol Delivery
tangi build dispatch.tg
bun try.ts
```

Look for the redacted inspection and the final confirmation. Next, remove `note` from the allowlist. The compiler points to the operation that can no longer clear it. Restore the field and use `expand` to see which operations your type exposes before integrating it into a larger project.

## Upgrade a form from 0.49

Apply upgrades manually on a clean copy. Replace `opaque type Id = string` with `#[opaque]` followed by `brand Id = string`. A record update such as `Delivery { note: None, ..saved }` becomes `Delivery { ...saved, note: None }`: order matters, and the explicit change must win.

Decide which comparisons mean “same contents” and switch those to `.eq()` with `#[derive(Eq)]` or a custom `impl Eq`. Leave identity checks alone. For 0.51, replace old control-state patches with sparse `Mutation<Delivery>` values: omit unchanged keys, assign values directly and use an own `None` to clear optional fields. Treat `Delivery.diff` as history, not patch input. Check, build and test your callers. Keep the old package and its clients together for rollback: a 0.49 build has no `Delivery(input)` or `Delivery.Input` for a new client to use.

For a busy queue, [inspect optimization decisions](/language/data/#check-what-a-hot-loop-actually-emits) before rewriting a readable loop. For automation, see the [agent contracts and failure cases](/reference.md).
