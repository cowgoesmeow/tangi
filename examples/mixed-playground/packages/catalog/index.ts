export interface Product { sku: string; cents: number; inStock: boolean }
const products: ReadonlyArray<Product> = [
  { sku: "tea", cents: 450, inStock: true },
  { sku: "mug", cents: 1200, inStock: false },
  { sku: "sample", cents: 0, inStock: true },
];
export const discounts: Record<string, number> = { TEA: 50, SAMPLE: 0 };
// Existing TypeScript inventory service: kept during incremental migration.
export function unitPrice(sku: string): number {
  const product = products.find(product => product.sku === sku);
  return product?.inStock ? product.cents : -1;
}
export function shippingCents(subtotal: number): number {
  return subtotal >= 2000 ? 0 : 300;
}
