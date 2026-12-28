const text = 'A😀e\u0301';
assert(units(text) === 5);
equal(points(text), ['A', '😀', 'e', '\u0301']);
equal(split(text, ''), ['A', '\ud83d', '\ude00', 'e', '\u0301']);
equal(split('a..b.', '.'), ['a', '', 'b', '']);
equal(split('', ''), []); equal(split('', ','), ['']);
equal(slice(text, 1, 2), ['😀']);
// Native JavaScript control: String.toArray deliberately differs from UTF-16 slicing.
assert(text.slice(1, 2) === '\ud83d');
assert(text.slice(1, 3) === '😀');
assert(text.slice(-2, 5) === 'e\u0301');
equal(points('\ud800'), ['\ud800']);
