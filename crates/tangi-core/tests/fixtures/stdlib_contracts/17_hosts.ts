async function exercise(): Promise<void> {
    assert(!url('/relative-without-base').ok);
    const parsed = url('https://example.test/a b?q=hello world');
    assert(parsed.ok && parsed.value.pathname === '/a%20b' && parsed.value.search === '?q=hello%20world');
    const params = query('q=hello+world&q=%2B&empty=&bad=%ZZ');
    assert(get(params, 'q') === 'hello world' && get(params, 'empty') === '' && get(params, 'missing') === undefined);
    equal(getAll(params, 'q'), ['hello world', '+']);
    assert(get(params, 'bad') === '%ZZ');
    assert(encoded(params) === 'q=hello+world&q=%2B&empty=&bad=%25ZZ');
    const offset = date('2024-01-02T03:04:05+02:00');
    assert(iso(offset) === '2024-01-02T01:04:05.000Z');
    assert(millis(offset) === Date.parse('2024-01-02T01:04:05Z'));
    assert(hour(offset) === offset.getHours()); // Local, deliberately not UTC.
    const invalid = date('not a date'); assert(Number.isNaN(millis(invalid)));
    const east = date('2024-01-02T03:04:05+14:00');
    const west = date('2024-01-01T03:04:05-10:00');
    assert(millis(east) === millis(west));
    assert(iso(east) === '2024-01-01T13:04:05.000Z');
    let badDate: unknown; try { iso(invalid); } catch (error) { badDate = error; }
    assert(badDate instanceof RangeError);
    const original = globalThis.fetch;
    try {
        // Controlled transport adapter: no network or production service is touched.
        globalThis.fetch = async () => new Response('unavailable', {status: 503});
        const status = await request('https://example.test');
        assert(status.ok && status.value.status === 503 && !status.value.ok);
        const malformed = await body(new Response('{'));
        assert(!malformed.ok && malformed.error instanceof Error);
        const incomplete = await body(new Response('{}'));
        assert(incomplete.ok && typeof incomplete.value === 'object');
        const failure = new Error('offline');
        globalThis.fetch = async () => { throw failure; };
        const rejected = await request('https://example.test');
        assert(!rejected.ok && rejected.error === failure);
        Reflect.deleteProperty(globalThis, 'fetch');
        const missing = await request('https://example.test');
        assert(!missing.ok && missing.error instanceof ReferenceError);
    } finally { globalThis.fetch = original; }
    const originalURL = globalThis.URL;
    try {
        Reflect.deleteProperty(globalThis, 'URL');
        const missing = url('https://example.test');
        assert(!missing.ok && missing.error.message.includes('URL'));
    } finally { globalThis.URL = originalURL; }
}
exercise().catch(error => { console.error(error); throw error; });
