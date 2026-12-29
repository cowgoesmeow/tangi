export interface Product {
  sku: string;
  cents: number;
  stock: number;
}

export async function shipping(cents: number): Promise<number> {
  return cents >= 2000 ? 0 : 300;
}
