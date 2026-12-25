import * as readings from '@example/readings';
import { matchResult, matchOption, unwrapOr } from '@example/readings/helpers';

if ('matchResult' in readings) throw Error('helper leaked into package root');
const events: string[] = [];
for (const input of [3, -1]) {
  const text: string = matchResult(readings.reading(input, 0), {
    Ok: n => n.toFixed(1),
    Err: reason => reason.toUpperCase(),
  });
  events.push(text);
}
const empty: string = matchOption(readings.label(''), {
  Some: name => name,
  None: () => { throw Error('empty string is present'); },
});
if (empty !== '' || unwrapOr(0, 9) !== 0 || events.join(',') !== '6.0,NEGATIVE') {
  throw Error('published package contract changed');
}
