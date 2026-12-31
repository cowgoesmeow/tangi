---
title: Did hiding my phone reveal my email?
description: Protect omitted settings, shrink a bad privacy edit and prove the rule on all 216 combinations.
---

A volunteer turns off phone sharing. The form sends only the changed field. If the server replaces the other two values with a default, a phone edit can change who sees the volunteer’s location. The most dangerous request is the one that says nothing about location.

[Open the privacy example](/playground/?example=visibility). The editor checks the code and shows the TypeScript guards. To run the experiment, save it locally as `visibility.test.tg`. Use a fresh directory so each command examines just this case.

## Tell “no” apart from silence

This is the decision at the center of the Wavelength visibility form. Concentrate on one organization and three saved switches. A saved switch is either on or off. Each edit has **three** possibilities: keep it (`None`), turn it on (`Some(true)`) or turn it off (`Some(false)`). A truthiness check would throw away the last instruction.

```tg title="visibility.test.tg"
export struct Visibility {
    showEmail: boolean,
    showPhone: boolean,
    showLocation: boolean,
}

export struct VisibilityPatch {
    showEmail: Option<boolean>,
    showPhone: Option<boolean>,
    showLocation: Option<boolean>,
}

fn choose(change: Option<boolean>, saved: boolean): boolean
    ensures change == None implies result == saved
    ensures change != None implies Some(result) == change
{
    match change {
        None -> saved,
        Some(value) -> value,
    }
}

export fn updateVisibility(
    current: Visibility,
    patch: VisibilityPatch,
): Visibility
    ensures patch.showEmail == None implies result.showEmail == current.showEmail
    ensures patch.showPhone == None implies result.showPhone == current.showPhone
    ensures patch.showLocation == None implies result.showLocation == current.showLocation
{
    Visibility {
        showEmail: choose(patch.showEmail, current.showEmail),
        showPhone: choose(patch.showPhone, current.showPhone),
        showLocation: choose(patch.showLocation, current.showLocation),
    }
}

property "updating settings twice is idempotent" (
    current: Visibility,
    patch: VisibilityPatch,
) {
    const once = updateVisibility(current, patch)
    const twice = updateVisibility(once, patch)

    assert once.showEmail == twice.showEmail
    assert once.showPhone == twice.showPhone
    assert once.showLocation == twice.showLocation
}
```

Read the first guarantee aloud: **if the edit omits email, the returned email setting equals the saved one**. When the edit supplies a value, that clause says nothing. The second clause on `choose` is what requires a supplied value to take effect. Matching on `Some(value)` preserves a deliberate false.

## Try sending it twice

Your phone times out after the server saves an edit. It sends exactly the same request again. Repeating the operation should leave the profile unchanged. The property constructs two fresh records and compares their contents, not their addresses.

```sh
tangi test visibility.test.tg --seed 73 --runs 200
tangi verify visibility.test.tg --json
```

The first command samples 200 pairs. The second needs [Z3](https://github.com/Z3Prover/z3/releases) on your path. It checks the helper, the three preservation rules and the property symbolically. There are eight saved profiles and 27 edits, so a proof of the property covers 216 pairs. Two hundred random samples may repeat a pair many times.

Change only the first fallback in the record to `choose(patch.showEmail, false)`. Run the tests again. The report gives the seed, failing case and a smaller input that still fails. Look for an enabled email setting and no email edit. Run `tangi prove visibility.test.tg updateVisibility --json` to ask for a witness independently of the seed. Undo the mistake before continuing.

## What could still go wrong?

A function that always returns `current` preserves every omitted value and is perfectly idempotent. It also ignores every edit. Try replacing the return expression with `current`. To catch that bug, add this assertion to the property after the last line:

```tg
assert patch.showPhone == Some(false) implies once.showPhone == false
```

Restore the implementation and keep the assertion. For full replacement semantics, add the corresponding positive and negative checks for each field. To prevent a rewrite from quietly deleting a promise, [compare against the trusted version](/correctness/refactor/).

## What if a change can be refused?

A volunteer must keep email visible. The server needs to tell the form whether it saved the request or declined it. A Boolean success flag would let a caller accidentally use an invalid new setting. A variant carries a value only on the accepted path.

```tg title="permission.test.tg"
enum Decision { Denied, Saved(boolean) }

fn decide(volunteer: boolean, requested: boolean): Decision
    ensures (volunteer && !requested) implies match result { Denied -> true, Saved(_) -> false }
{
    if volunteer && !requested { Denied } else { Saved(requested) }
}

property "permission checks preserve an accepted edit" (volunteer: boolean, requested: boolean) {
    const decision = decide(volunteer, requested)

    assert match decision {
        Denied -> volunteer && !requested,
        Saved(value) -> value == requested && (!volunteer || value),
    }
}
```

Run `tangi verify permission.test.tg`. Change the accepted branch to `Saved(true)`. The function still denies a forbidden request, but the property finds a non-volunteer whose choice was lost. This separate decision happens only when a request actually specifies an email preference.

The actual application also distinguishes a saved unanswered value from false. Its request adapter looks up the organization, checks whether the volunteer may hide email and handles persistence. This proof addresses the three Boolean switches after that boundary. It makes no claim about permissions, missing organizations or concurrent database writes.
