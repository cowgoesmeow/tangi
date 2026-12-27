import { coupon, findBundle, receipt } from "../../packages/checkout/index";
export const receipts: string[] = [
  receipt("tea", 2),
  receipt("tea", 5),
  receipt("sample", 1),
  receipt("mug", 1),
  receipt("missing", 1),
  receipt("tea", 0),
  coupon("TEA"), coupon("SAMPLE"), coupon("toString"),
  findBundle([["tea"], ["tea", "cup"]], ["tea", "cup"]),
  findBundle([["tea", "cup"]], ["cup", "tea"]),
];
console.log(JSON.stringify(receipts));
