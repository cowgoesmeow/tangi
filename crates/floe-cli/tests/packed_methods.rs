#[path = "fixtures/packed_monorepo/harness.rs"]
mod harness;

#[test]
fn packed_generic_methods_preserve_receiver_and_method_type_parameters() {
    harness::verify_packed_domain(
        "export {};",
        r#"
export struct Box<T> { value: T }
export impl Box<T> {
    fn new(value: T): Box<T> { Box { value } }
    fn get(self): T { self.value }
    fn map<U>(self, f: (T) -> U): Box<U> { Box { value: f(self.value) } }
    fn replace<U>(self, value: U): Box<U> { Box { value } }
}
export fn sample() { Box.new("Ada").map((name) => name.length) }
"#,
        r#"
import { Box, sample } from '@app/domain';
const text: Box<string> = Box.new('Ada');
const mapped = Box.map(text, value => value.length);
const inferredBox: Box<number> = mapped;
const replaced: Box<boolean> = Box.replace(inferredBox, true);
const explicit = Box.map<number, string>(text, value => value.length + 1);
const callback = (value: string): { label: string } => ({ label: value });
const object = Box.map(text, callback);
const name: string = Box.get(object).label;
const inferred: number = Box.get(sample());
if (Box.get(mapped) !== 3 || !Box.get(replaced) || Box.get(explicit) !== 4
    || name !== 'Ada' || inferred !== 3) throw Error('packed generic methods');
if (false) {
  // @ts-expect-error a receiver must constrain the callback input
  Box.map(text, (value: number) => value + 1);
  // @ts-expect-error method-level type parameters must not reuse the receiver parameter
  const wrong: Box<string> = mapped;
  // @ts-expect-error get must retain the instantiated receiver output
  const wrongGet: string = Box.get(mapped);
  // @ts-expect-error constructor type arguments must constrain their input
  Box.new<number>('Ada');
  // @ts-expect-error explicitly instantiated map must constrain its output
  Box.map<number, string>(text, value => value);
}
"#,
    );
}
