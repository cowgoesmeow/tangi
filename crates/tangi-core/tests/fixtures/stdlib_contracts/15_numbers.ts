for (const input of ['', ' ', '\n', '12px', 'NaN', '1e', '--1', '0x10', 'Infinity', '-Infinity', '1e999']) assert(!parse(input).ok);
for (const [input, expected] of [['0', 0], [' 2 ', 2], ['+1.5', 1.5], ['-.5', -.5], ['1e2', 100]] as const) {
    const value = parse(input); assert(value.ok && Object.is(value.value, expected));
}
const negativeZero = parse('-0'); assert(negativeZero.ok && Object.is(negativeZero.value, -0));
assert(finite(-0) && !finite(Infinity) && !finite(NaN));
assert(integer(-0) && integer(1e20) && !integer(1.5) && !integer(Infinity));
assert(fixed(1.005, 2) === '1.00' && fixed(2.55, 1) === '2.5');
assert(fixed(-0, 2) === '0.00' && fixed(Infinity, 2) === 'Infinity');
assert(text(-0) === '0' && text(NaN) === 'NaN');
for (const digits of [-1, 101]) {
    let error: unknown; try { fixed(1, digits); } catch (cause) { error = cause; }
    assert(error instanceof RangeError);
}
