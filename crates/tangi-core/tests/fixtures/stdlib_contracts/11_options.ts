for (const run of [bind, piped]) {
    const visits: (number | null)[] = [];
    assert(run(undefined, () => { throw Error('absent callback'); }) === undefined);
    assert(run(0, value => { visits.push(value); return ''; }) === '');
    assert(run(null, value => { visits.push(value); return undefined; }) === undefined);
    equal(visits, [0, null]);
    const failure = new Error('callback');
    let caught: unknown;
    try { run(0, () => { throw failure; }); } catch (error) { caught = error; }
    assert(caught === failure);
}
