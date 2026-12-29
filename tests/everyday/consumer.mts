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
