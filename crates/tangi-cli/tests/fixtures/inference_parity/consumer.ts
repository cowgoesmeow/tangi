import { echo, sizes, labels, stringSize, numberLabel, nested, piped, named, defaultValue, explicitDefault, omittedSuffix, suppliedSuffix, restEmpty, restValues, promisedSize, pipedPromise } from '@qualification/inference';
import { identity, transform, describe, apply, constrained, defaulted, optional, rest, promised } from '@qualification/sdk';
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
const input = ['', 'Tangi'];
const expectedSizes = transform(input, word => word.length);
const expectedLabels = transform(expectedSizes, n => describe(n));
if (JSON.stringify(sizesContract(input)) !== JSON.stringify(expectedSizes)
    || JSON.stringify(sizesReverse(input)) !== JSON.stringify(expectedSizes)
    || JSON.stringify(labelsContract(expectedSizes)) !== JSON.stringify(expectedLabels)
    || JSON.stringify(pipedContract(input)) !== JSON.stringify(expectedLabels)
    || stringContract('abc') !== describe('abc')
    || numberContract(7) !== describe(7)
    || nestedContract('abcd') !== apply(identity('abcd'), word => describe(word))) throw Error('inference runtime parity');
const namedContract: (value: { name: string; count: number }) => { name: string; count: number } = named;
const namedReverse: typeof named = value => constrained(value);
const defaultContract: () => string | undefined = defaultValue;
const defaultReverse: typeof defaultValue = () => defaulted();
const explicitContract: (value: number) => number | undefined = explicitDefault;
const explicitReverse: typeof explicitDefault = value => defaulted(value);
const omittedContract: (value: string) => string = omittedSuffix;
const suppliedContract: (value: string, suffix: string) => string = suppliedSuffix;
const emptyRestContract: (value: string) => string = restEmpty;
const restContract: (value: string, first: number, second: number) => string = restValues;
const promiseContract: (value: Promise<string>) => Promise<number> = promisedSize;
const promiseReverse: typeof promisedSize = value => promised(value, word => word.length);
const promisePipeContract: (value: Promise<string>) => Promise<string> = pipedPromise;
const promisePipeReverse: typeof pipedPromise = value => promised(promised(value, word => describe(word)), n => describe(n));
const record = { name: 'Tangi', count: 3 };
if (namedContract(record) !== constrained(record) || namedReverse(record) !== record
    || defaultContract() !== defaulted() || defaultReverse() !== undefined
    || explicitContract(3) !== defaulted(3) || explicitReverse(4) !== 4
    || omittedContract('x') !== optional('x')
    || suppliedContract('x', '?') !== optional('x', '?')
    || emptyRestContract('x') !== rest('x')
    || restContract('x', 1, 2) !== rest('x', 1, 2)
    || await promiseContract(Promise.resolve('abc')) !== 3
    || await promiseReverse(Promise.resolve('abcd')) !== 4
    || await promisePipeContract(Promise.resolve('abc')) !== 'number:3'
    || await promisePipeReverse(Promise.resolve('abcd')) !== 'number:4') throw Error('extended inference runtime parity');
if (false) {
  // @ts-expect-error omitting the suffix does not widen the first argument
  omittedSuffix(7);
  // @ts-expect-error the default suffix still produces text
  const wrongOmitted: number = omittedSuffix('x');
  // @ts-expect-error an empty rest list still requires a string prefix
  restEmpty(7);
  // @ts-expect-error no trailing arguments still yields text
  const wrongEmpty: number = restEmpty('x');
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
  // @ts-expect-error constrained identity retains extra properties
  const wrongNamed: { name: string; count: string } = named(record);
  // @ts-expect-error generic default is string, not number or any
  const wrongDefault: number | undefined = defaultValue();
  // @ts-expect-error supplied generic argument remains number
  const wrongExplicit: string | undefined = explicitDefault(1);
  // @ts-expect-error optional return remains string
  const wrongOptional: number = suppliedSuffix('x', '?');
  // @ts-expect-error rest return remains string
  const wrongRest: number = restValues('x', 1, 2);
  // @ts-expect-error Promise callback result remains number
  const wrongPromise: Promise<string> = promisedSize(Promise.resolve('x'));
  // @ts-expect-error piped Promise callback result remains string
  const wrongPromisePipe: Promise<number> = pipedPromise(Promise.resolve('x'));
  // @ts-expect-error constrained argument requires name
  named({ count: 1 });
  // @ts-expect-error optional adapter accepts string suffix only
  suppliedSuffix('x', 1);
  // @ts-expect-error rest adapter accepts numeric values only
  restValues('x', 'bad', 2);
  // @ts-expect-error Promise input remains string
  promisedSize(Promise.resolve(1));
  // @ts-expect-error piped Promise input remains string
  pipedPromise(Promise.resolve(1));
}
