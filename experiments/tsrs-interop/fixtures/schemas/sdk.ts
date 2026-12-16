import { type } from "arktype";
import { initTRPC, TRPCError } from "@trpc/server";
import { getHTTPStatusCodeFromError } from "@trpc/server/http";

const person = type({ name: "string", age: "number >= 0" });
const t = initTRPC.create();
const router = t.router({
  greet: t.procedure.input(person).query(({ input }) => ({ label: `hello:${input.name}`, age: input.age })),
  denied: t.procedure.query(() => { throw new TRPCError({ code: "FORBIDDEN", message: "blocked" }); }),
});
const caller = router.createCaller({});
export async function greet(name: string, age: number): Promise<{ label: string; age: number }> {
  return caller.greet({ name, age });
}
export async function denied(): Promise<string> {
  return caller.denied();
}
// Direct getHTTPStatusCodeFromError(forbiddenError()) is rejected with E059:
// its re-exported return becomes any/unknown in the current foreign projection.
export function forbiddenStatus(): number {
  return getHTTPStatusCodeFromError(new TRPCError({ code: "FORBIDDEN" }));
}
