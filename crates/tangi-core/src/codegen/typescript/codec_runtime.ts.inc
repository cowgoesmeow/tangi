(() => {
  const definitions: any[] = [$DEFINITIONS];
  const fields: any[] = [$FIELDS];
  const history = $HISTORY;
  const plain = $PLAIN;
  const marker = globalThis.Symbol();
  const own = (value: any, key: PropertyKey): boolean => globalThis.Object.prototype.hasOwnProperty.call(value, key);
  const fail = (path: (string | number)[], message: string, code = 'invalid'): never => {
    throw { [marker]: true, issues: [{ path, code, message }] };
  };
  const object = (value: any, path: (string | number)[]): void => {
    if (value === null || typeof value !== 'object' || globalThis.Array.isArray(value)) fail(path, 'Expected an object');
  };
  const keys = (value: any, allowed: string[], path: (string | number)[]): void => {
    object(value, path);
    for (const key of globalThis.Reflect.ownKeys(value)) {
      if (typeof key !== 'string' || !allowed.includes(key)) fail([...path, String(key)], 'Unknown key', 'unknown_key');
    }
  };
  const required = (value: any, key: string, path: (string | number)[]): any => {
    if (!own(value, key) || value[key] === undefined) fail([...path, key], 'Required value', 'required');
    return value[key];
  };
  const walk = $ASYNC(schema: any, value: any, path: (string | number)[]): $WALKRETURN => {
    const kind = schema[0];
    if (kind === 'ref') return $AWAITwalk(definitions[schema[1]], value, path);
    if (kind === 'brand') {
      const checked = $AWAITwalk(schema[1], value, path);
      const result = $AWAITschema[2](checked);
      if (schema[3] && !result.ok) {
        const error = result.error;
        if (error && globalThis.Array.isArray(error.issues)) {
          throw { [marker]: true, issues: error.issues.map((issue: any) => ({ ...issue, path: [...path, ...(issue.path || [])] })) };
        }
        if (error && typeof error.message === 'string') {
          throw { [marker]: true, issues: [{ path: [...path, ...(error.path || [])], code: error.code || 'validation', message: error.message }] };
        }
        throw error;
      }
      // Brand constructors validate; they never replace the canonical value.
      return checked;
    }
    if (kind === 'mutation') {
      keys(value, schema[1].map((field: any) => field[0]), path);
      const result: any = globalThis.Object.create(null);
      for (const [key, optional, child] of schema[1]) {
        if (!own(value, key)) continue;
        const entry = required(value, key, path);
        const at = [...path, key];
        if (schema[2]) {
          result[key] = entry === null && optional ? undefined : $AWAITwalk(child, entry, at);
        } else {
          object(entry, at);
          if (entry.tag === 'clear') {
            keys(entry, ['tag'], at);
            if (!optional) fail(at, 'Cannot clear a required field');
            result[key] = undefined;
          } else if (entry.tag === 'set') {
            keys(entry, ['tag', 'value'], at);
            result[key] = $AWAITwalk(child, required(entry, 'value', at), [...at, 'value']);
          } else fail([...at, 'tag'], 'Expected set or clear');
        }
      }
      return result;
    }
    if (kind === 'option') {
      object(value, path);
      if (value.tag === 'none') { keys(value, ['tag'], path); return undefined; }
      if (value.tag !== 'some') fail([...path, 'tag'], 'Expected some or none');
      keys(value, ['tag', 'value'], path);
      return $AWAITwalk(schema[1], required(value, 'value', path), [...path, 'value']);
    }
    if (kind === 'union') {
      let first: any;
      for (const branch of schema[1]) {
        try { return $AWAITwalk(branch, value, path); }
        catch (error: any) { if (!error || error[marker] !== true) throw error; first ||= error; }
      }
      if (first) throw first;
      return fail(path, 'No matching union member');
    }
    if (kind === 'record') {
      keys(value, schema[1].map((field: any) => field[0]), path);
      let result = value;
      for (const [key, child] of schema[1]) {
        let resolved = child;
        while (resolved[0] === 'ref') resolved = definitions[resolved[1]];
        if (!own(value, key) && resolved[0] === 'option') continue;
        const item = $AWAITwalk(child, required(value, key, path), [...path, key]);
        if (item !== value[key]) { if (result === value) result = { ...value }; result[key] = item; }
      }
      return result;
    }
    if (kind === 'array' || kind === 'tuple') {
      if (!globalThis.Array.isArray(value)) fail(path, 'Expected an array');
      if (kind === 'tuple' && value.length !== schema[1].length) fail(path, 'Incorrect tuple length');
      let result = value;
      for (let index = 0; index < value.length; index++) {
        if (!own(value, index)) fail([...path, index], 'Expected a dense array', 'sparse_array');
        const item = $AWAITwalk(kind === 'tuple' ? schema[1][index] : schema[1], value[index], [...path, index]);
        if (item !== value[index]) { if (result === value) result = value.slice(); result[index] = item; }
      }
      return result;
    }
    if (kind === 'literal' ? value !== schema[1] : kind === 'null' ? value !== null : typeof value !== kind || (kind === 'number' && !globalThis.Number.isFinite(value))) {
      fail(path, 'Expected ' + (kind === 'literal' ? globalThis.JSON.stringify(schema[1]) : kind));
    }
    return value;
  };
  const encodeValue = (schema: any, value: any): any => {
    const kind = schema[0];
    if (kind === 'ref') return encodeValue(definitions[schema[1]], value);
    if (kind === 'brand') return encodeValue(schema[1], value);
    if (kind === 'mutation') {
      const result: any = globalThis.Object.create(null);
      for (const [key, optional, child] of schema[1]) {
        if (!own(value, key)) continue;
        if (value[key] === undefined) {
          if (!optional) throw new globalThis.TypeError('Cannot clear required field: ' + key);
          result[key] = schema[2] ? null : { tag: 'clear' };
        } else {
          const item = encodeValue(child, value[key]);
          result[key] = schema[2] ? item : { tag: 'set', value: item };
        }
      }
      return result;
    }
    if (kind === 'option') return value === undefined ? { tag: 'none' } : { tag: 'some', value: encodeValue(schema[1], value) };
    if (kind === 'record') {
      const result: any = globalThis.Object.create(null);
      for (const [key, child] of schema[1]) {
        if (value[key] !== undefined) result[key] = encodeValue(child, value[key]);
      }
      return result;
    }
    if (kind === 'array' || kind === 'tuple') {
      if (!globalThis.Array.isArray(value)) throw new globalThis.TypeError('Expected an array');
      if (kind === 'tuple' && value.length !== schema[1].length) throw new globalThis.TypeError('Incorrect tuple length');
      for (let index = 0; index < value.length; index++) {
        if (!own(value, index)) throw new globalThis.TypeError('Expected a dense array at index ' + index);
      }
      return value.map((item: any, index: number) => encodeValue(kind === 'tuple' ? schema[1][index] : schema[1], item));
    }
    if (kind === 'union') {
      // Only representation structure is inspected: encoding never calls a validator.
      const matches = (branch: any, item: any): boolean => {
        if (branch[0] === 'ref') return matches(definitions[branch[1]], item);
        if (branch[0] === 'brand') return matches(branch[1], item);
        if (branch[0] === 'union') return branch[1].some((part: any) => matches(part, item));
        if (branch[0] === 'literal') return item === branch[1];
        if (branch[0] === 'null') return item === null;
        if (branch[0] === 'array' || branch[0] === 'tuple') {
          if (!globalThis.Array.isArray(item)) return false;
          if (branch[0] === 'tuple' && item.length !== branch[1].length) return false;
          for (let index = 0; index < item.length; index++) {
            if (!own(item, index)) return false;
            if (!matches(branch[0] === 'tuple' ? branch[1][index] : branch[1], item[index])) return false;
          }
          return true;
        }
        if (branch[0] === 'record') return item !== null && typeof item === 'object' && !globalThis.Array.isArray(item) && branch[1].every(([key, child]: any) => matches(child, item[key]));
        if (branch[0] === 'option') return item === undefined || matches(branch[1], item);
        return typeof item === branch[0];
      };
      const branch = schema[1].find((part: any) => matches(part, value));
      if (branch) return encodeValue(branch, value);
    }
    return value;
  };
  return {
    decode: $ASYNC(input: unknown): $DECODERETURN => {
      try {
        keys(input, fields.map((field: any) => field[0]), []);
        const value = input as any;
        const result: any = globalThis.Object.create(null);
        for (const [key, optional, schema, replay] of fields) {
          if (!own(value, key)) continue;
          const entry = required(value, key, []);
          const path = [key];
          if (!history) {
            if (plain) {
              result[key] = entry === null && optional ? undefined : $AWAITwalk(schema, entry, path);
              continue;
            }
            object(entry, path);
            if (entry.tag === 'clear') {
              keys(entry, ['tag'], path);
              if (!optional) fail(path, 'Cannot clear a required field');
              result[key] = undefined;
            } else if (entry.tag === 'set') {
              keys(entry, ['tag', 'value'], path);
              result[key] = $AWAITwalk(schema, required(entry, 'value', path), [...path, 'value']);
            } else fail([...path, 'tag'], 'Expected set or clear');
          } else {
            object(entry, path);
            if (entry.tag === 'added' || entry.tag === 'removed') {
              keys(entry, ['tag', 'value'], path);
              if (!optional) fail(path, 'Added and removed require an optional field');
              const item = $AWAITwalk(schema, required(entry, 'value', path), [...path, 'value']);
              result[key] = entry.tag === 'added' ? { before: undefined, after: item } : { before: item, after: undefined };
            } else if (entry.tag === 'updated') {
              keys(entry, ['tag', 'before', 'after'], path);
              const before = $AWAITwalk(schema, required(entry, 'before', path), [...path, 'before']);
              const after = $AWAITwalk(schema, required(entry, 'after', path), [...path, 'after']);
              result[key] = { before, after };
              if (replay) result[key][globalThis.Symbol.for('tangi.mutation.replay')] = replay;
            } else fail([...path, 'tag'], 'Expected added, removed or updated');
          }
        }
        return { ok: true as const, value: result };
      } catch (error: any) {
        if (!error || error[marker] !== true) throw error;
        return { ok: false as const, error: { issues: error.issues } };
      }
    },
    encode: (value: any): unknown => {
      const result: any = globalThis.Object.create(null);
      for (const [key, optional, schema] of fields) {
        if (!own(value, key)) continue;
        const entry = value[key];
        if (!history) {
          if (entry === undefined) {
            if (!optional) throw new globalThis.TypeError('Cannot clear required field: ' + key);
            result[key] = plain ? null : { tag: 'clear' };
          } else {
            const item = encodeValue(schema, entry);
            result[key] = plain ? item : { tag: 'set', value: item };
          }
        } else {
          const before = entry.before;
          const after = entry.after;
          if (before === undefined || after === undefined) {
            if (!optional || before === after) throw new globalThis.TypeError('Invalid history pair: ' + key);
            result[key] = before === undefined ? { tag: 'added', value: encodeValue(schema, after) } : { tag: 'removed', value: encodeValue(schema, before) };
          } else result[key] = { tag: 'updated', before: encodeValue(schema, before), after: encodeValue(schema, after) };
        }
      }
      return result;
    },
  };
})()
