async function exercise(): Promise<void> {
    const events: string[] = [];
    const {promise: pending, resolve: release} = Promise.withResolvers<number>();
    const sequence = sequential(() => { events.push('first'); return pending; }, async value => { events.push('next'); return value + 1; });
    equal(events, ['first']); release(2);
    equal(await sequence, 3); equal(events, ['first', 'next']);
    const {promise: a, resolve: left} = Promise.withResolvers<number>();
    const {promise: b, resolve: right} = Promise.withResolvers<number>();
    const together = parallel(
        () => { events.push('a'); return a; },
        () => { events.push('b'); return b; }
    );
    equal(events.slice(-2), ['a', 'b']);
    right(2); left(1);
    equal(await together, [1, 2]);
    equal(await all([]), []); equal(await settled([]), []);
    const failure = new Error('transport');
    const results = await settled([Promise.resolve(0), Promise.reject(failure), Promise.reject('primitive')]);
    assert(results[0].status === "fulfilled" && results[0].value === 0);
    assert(results[1].status === "rejected" && results[1].reason === failure);
    assert(results[2].status === "rejected" && results[2].reason === "primitive");
    for (const run of [() => all([Promise.reject(failure)]), () => sequential(() => Promise.reject(failure), async () => { throw Error('unreachable'); })]) {
        let caught: unknown; try { await run(); } catch (error) { caught = error; }
        assert(caught === failure);
    }
    equal(await firstSuccess([Promise.reject(failure), Promise.resolve(0)]), 0);
    let aggregate: unknown; try { await firstSuccess([]); } catch (error) { aggregate = error; }
    assert(aggregate instanceof AggregateError && aggregate.errors.length === 0);
    equal(await race([Promise.resolve(3), new Promise<number>(() => {})]), 3);
    const early = {ok: false as const, error: 'domain'};
    equal(await domain(early, async () => { throw Error('early callback'); }), early);
    let rejected: unknown;
    try { await domain({ok: true, value: 0}, async () => { throw failure; }); } catch (error) { rejected = error; }
    assert(rejected === failure);
}
exercise().catch(error => { console.error(error); throw error; });
