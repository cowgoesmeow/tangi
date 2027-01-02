(async <Output>(
  schema: { readonly "~standard": {
    readonly version: 1;
    readonly vendor: string;
    readonly types?: { readonly output: Output } | undefined;
    readonly validate: (input: unknown) =>
      | { readonly value: Output; readonly issues?: undefined }
      | { readonly issues: readonly { readonly message: string; readonly path?: readonly (PropertyKey | { readonly key: PropertyKey })[] | undefined }[] }
      | PromiseLike<{ readonly value: Output; readonly issues?: undefined } | { readonly issues: readonly { readonly message: string; readonly path?: readonly (PropertyKey | { readonly key: PropertyKey })[] | undefined }[] }>;
  } }, input: unknown,
) => {
  const result = await schema["~standard"].validate(input);
  return result.issues === undefined
    ? { ok: true as const, value: result.value }
    : { ok: false as const, error: result.issues };
})
