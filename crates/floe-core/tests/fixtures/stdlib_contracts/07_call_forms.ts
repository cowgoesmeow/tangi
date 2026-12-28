for (const run of [direct, piped]) {
    const events: string[] = [];
    equal(run(() => { events.push('source'); return [2, 1, 2]; }, () => {
        events.push('factory'); return value => { events.push(String(value)); return value * 2; };
    }), [4, 2, 4]);
    equal(events, ['source', 'factory', '2', '1', '2']);
}
for (const run of [receiver, mapDirect, mapPiped]) {
    let evaluations = 0;
    const source = () => { evaluations++; return new Map([[2, 'two']]); };
    assert(run(source, 2) === 'two');
    assert(run(source, 3) === undefined);
    assert(evaluations === 2);
}

const events: string[] = [];
const captured = partial(() => { events.push('factory'); return n => { events.push(String(n)); return n * 2; }; });
equal(events, ['factory']);
equal(captured([2, 1]), [4, 2]);
equal(captured([3]), [6]);
equal(events, ['factory', '2', '1', '3']);