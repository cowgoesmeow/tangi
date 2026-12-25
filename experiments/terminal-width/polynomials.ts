// SPDX-License-Identifier: Apache-2.0
// Adapted from @thi.ng/math 5.15.0, packages/math/src/step.ts.
// Copyright Karsten Schmidt and contributors; see POLYNOMIALS-LICENSE.
// Only the FnN/FnN3 aliases and arrow declarations are expanded to explicit
// function signatures. The original implementation expressions are unchanged.
export function smoothStep01(x: number): number {
  return x * x * (3 - 2 * x);
}

export function smootherStep01(x: number): number {
  return x * x * x * (x * (x * 6 - 15) + 10);
}

export function expStep(k: number, n: number, x: number): number {
  return 1 - Math.exp(-k * Math.pow(x, n));
}
