import { receipt } from "../../packages/checkout/index";
export const receipts: string[] = [
  receipt("tea", 2),
  receipt("tea", 5),
  receipt("sample", 1),
  receipt("mug", 1),
  receipt("missing", 1),
  receipt("tea", 0),
];
console.log(JSON.stringify(receipts));
