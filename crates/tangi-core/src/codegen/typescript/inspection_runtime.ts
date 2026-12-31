((value: unknown, root: unknown, definitions: Record<string, unknown>): unknown => {
  type Schema = { kind: string; fields?: [string, Schema][]; item?: Schema; items?: Schema[]; name?: string; variants?: Record<string, Schema> };
  const active = new globalThis.WeakSet<object>();
  const view = (value: unknown, schema: Schema): unknown => {
    if (schema.kind === "ref") return view(value, (definitions[schema.name!] as Schema | undefined) ?? { kind: "redact" });
    if (schema.kind === "redact") return "[REDACTED]";
    if (value === null || value === undefined) return value;
    if (schema.kind === "primitive") return typeof value === "object" || typeof value === "function" ? "[REDACTED]" : value;
    if (schema.kind === "option") return view(value, schema.item!);
    if (typeof value !== "object") return "[REDACTED]";
    if (active.has(value)) return "[Circular]";
    active.add(value);
    try {
      if (schema.kind === "array" && globalThis.Array.isArray(value)) return globalThis.Array.from(value, item => view(item, schema.item!));
      if (schema.kind === "tuple" && globalThis.Array.isArray(value)) return schema.items!.map((item, index) => view(value[index], item));
      if (schema.kind === "set" && value instanceof globalThis.Set) return globalThis.Array.from(value, item => view(item, schema.item!));
      if (schema.kind === "map" && value instanceof globalThis.Map) return globalThis.Array.from(value, ([key, item]) => [view(key, schema.items![0]), view(item, schema.items![1])]);
      if (schema.kind === "dictionary") return globalThis.Object.keys(value).map(key => {
        const descriptor = globalThis.Object.getOwnPropertyDescriptor(value, key);
        return [view(key, schema.items![0]), descriptor && "value" in descriptor ? view(descriptor.value, schema.items![1]) : "[REDACTED]"];
      });
      if (schema.kind === "result") {
        const ok = globalThis.Object.getOwnPropertyDescriptor(value, "ok");
        if (!ok || !("value" in ok) || typeof ok.value !== "boolean") return "[REDACTED]";
        return viewRecord(value, { kind: "record", fields: [["ok", { kind: "primitive" }], [ok.value ? "value" : "error", schema.items![ok.value ? 0 : 1]]] });
      }
      if (schema.kind === "union") {
        const tag = globalThis.Object.getOwnPropertyDescriptor(value, "__tag");
        if (!tag || !("value" in tag) || typeof tag.value !== "string") return "[REDACTED]";
        return viewRecord(value, schema.variants?.[tag.value] ?? { kind: "redact" });
      }
      if (schema.kind === "record") return viewRecord(value, schema);
      return "[REDACTED]";
    } finally { active.delete(value); }
  };
  const viewRecord = (value: object, schema: Schema): unknown => {
    if (schema.kind !== "record") return "[REDACTED]";
    // Never hand the console original objects, getters, custom inspectors or toJSON hooks.
    const result = globalThis.Object.create(null) as Record<string, unknown>;
    for (const [key, field] of schema.fields!) {
      const descriptor = globalThis.Object.getOwnPropertyDescriptor(value, key);
      if (descriptor) result[key] = "value" in descriptor ? view(descriptor.value, field) : "[REDACTED]";
    }
    return result;
  };
  return view(value, root as Schema);
})