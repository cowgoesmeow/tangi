for (const value of ['{', '{"age":}', 'undefined', '{"age":1,}']) {
    const result = parse(value); assert(!result.ok && typeof result.error.message === 'string');
}
// Parsing returns unknown: a successful parse is deliberately not schema validation.
const incomplete = parse('{}');
assert(incomplete.ok);
const isPerson = (value: unknown): value is {name: string; age: number} =>
    typeof value === 'object' && value !== null && 'name' in value && typeof value.name === 'string' &&
    'age' in value && typeof value.age === 'number';
if (incomplete.ok) assert(!isPerson(incomplete.value));
for (const input of ['null', '[]', '{"name":"Ada"}', '{"name":"Ada","age":"18"}']) {
    const result = parse(input); assert(result.ok && !isPerson(result.value));
}
const valid = parse('{"name":"Ada","age":18}');
assert(valid.ok && isPerson(valid.value) && valid.value.age === 18);
const primitive = parse('false'); assert(primitive.ok && primitive.value === false);
