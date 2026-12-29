import { type Product, shipping } from "@everyday/catalog";
import { checkout } from "@everyday/checkout";

type Receipt = { ok: true; value: number } | { ok: false; error: string };
async function reference(items: Product[], sku: string, quantity: number): Promise<Receipt> {
  const product = items.findLast(item => item.sku === sku);
  if (!product) return { ok: false, error: "missing" };
  if (quantity <= 0) return { ok: false, error: "quantity" };
  if (product.stock < quantity) return { ok: false, error: "stock" };
  const cents = product.cents * quantity;
  return { ok: true, value: cents + await shipping(cents) };
}

const products = [
  { sku: "book", stock: 1, cents: 100 },
  { sku: "free", stock: 1, cents: 0 },
  { sku: "book", stock: 3, cents: 1000 },
];
for (const [sku, count] of [["missing", 0], ["free", 1], ["book", 0], ["book", 1], ["book", 2], ["book", 4]] as const) {
  const actual: Receipt = await checkout(products, sku, count);
  const expected = await reference(products, sku, count);
  if (expected.ok ? !actual.ok || actual.value !== expected.value : actual.ok || actual.error !== expected.error) {
    throw new Error(JSON.stringify({ sku, count, actual, expected }));
  }
}

// The generated package must retain both its public signature and privacy.
// @ts-expect-error subtotal is package-internal
export type Internal = typeof import("@everyday/checkout").subtotal;
// @ts-expect-error the package does not publish its inventory representation
export type Private = import("@everyday/checkout").Inventory<string>;
export const typed: (items: Product[], sku: string, count: number) => Promise<Receipt> = checkout;
// @ts-expect-error quantity must not widen to unknown or any
export const bad: (items: Product[], sku: string, count: boolean) => Promise<Receipt> = checkout;
