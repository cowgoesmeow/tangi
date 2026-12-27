import { echo, sizes, labels, stringSize, numberLabel, nested, piped } from '@qualification/inference';
import { identity, transform, describe, apply } from '@qualification/sdk';
// Check both assignment directions: declarations must not silently narrow the
// valid official TypeScript contract, or widen it to unknown/any.
const echoContract: typeof identity = echo;
const echoReverse: typeof echo = identity;
const sizesContract: (values: string[]) => number[] = sizes;
const sizesReverse: typeof sizes = values => transform(values, word => word.length);
const labelsContract: (values: number[]) => string[] = labels;
const stringContract: (value: string) => number = stringSize;
const numberContract: (value: number) => string = numberLabel;
const nestedContract: (value: string) => number = nested;
const pipedContract: (values: string[]) => string[] = piped;
const literal: 'kept' = echoContract('kept');
const object = { value: 42 };
if (echoReverse(object) !== object || literal !== 'kept') throw Error('generic identity');
const input = ['', 'Floe'];
const expectedSizes = transform(input, word => word.length);
const expectedLabels = transform(expectedSizes, n => describe(n));
if (JSON.stringify(sizesContract(input)) !== JSON.stringify(expectedSizes)
    || JSON.stringify(sizesReverse(input)) !== JSON.stringify(expectedSizes)
    || JSON.stringify(labelsContract(expectedSizes)) !== JSON.stringify(expectedLabels)
    || JSON.stringify(pipedContract(input)) !== JSON.stringify(expectedLabels)
    || stringContract('abc') !== describe('abc')
    || numberContract(7) !== describe(7)
    || nestedContract('abcd') !== apply(identity('abcd'), word => describe(word))) throw Error('inference runtime parity');
if (false) {
  // @ts-expect-error generic identity must not erase the concrete payload
  const wrongIdentity: number = echo('text');
  // @ts-expect-error callback output is number, not any
  const wrongSizes: string[] = sizes(input);
  // @ts-expect-error overloaded numeric branch returns string
  const wrongLabels: number[] = labels([1]);
  // @ts-expect-error overloaded string branch returns number
  const wrongString: string = stringSize('x');
  // @ts-expect-error overloaded numeric branch returns string
  const wrongNumber: number = numberLabel(1);
  // @ts-expect-error nested callback result remains number
  const wrongNested: string = nested('x');
  // @ts-expect-error multi-stage callback inference preserves final output
  const wrongPipe: number[] = piped(input);
  // @ts-expect-error imported parameter constraints remain visible
  sizes([1]);
  // @ts-expect-error numeric input only
  labels(['wrong']);
  // @ts-expect-error string overload only
  stringSize(1);
  // @ts-expect-error numeric overload only
  numberLabel('wrong');
  // @ts-expect-error nested callback accepts a string
  nested(false);
  // @ts-expect-error pipeline input must remain string[]
  piped([1]);
}
