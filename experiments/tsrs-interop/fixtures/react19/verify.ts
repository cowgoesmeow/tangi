import assert from "node:assert/strict";
import { build, reject } from "../sdk";
import { renderToStaticMarkup } from "react-dom/server";
import { createRef } from "react";
import { Panel, buttonRef, clicks, onButtonClick } from "./sdk";

build(import.meta.dir, "sdk.tsx");
const api = await import("./.tangi/main.tsx");
assert.equal(renderToStaticMarkup(api.view("A&B")), '<button title="A&amp;B"><span>A&amp;B</span></button>');
const event = new Event("click", { cancelable: true });
api.prevent().props.onClick(event);
assert.equal(event.defaultPrevented, true);
assert.equal(renderToStaticMarkup(api.button()), "<button>Go</button>");
const element = api.view("ref");
assert.equal(element.props.title, "ref");
assert.equal(element.props.ref.current, null);
assert.equal(element.props.children.type, "span");
const ref = createRef<HTMLButtonElement>();
const rendered = Panel({ title: "ref", ref, children: "child" });
assert.equal(rendered.props.ref, ref);
assert.equal(rendered.props.children, "child");
let focused = false;
// No DOM is available: invoke the real React handler with the minimal event fields it consumes.
onButtonClick({ currentTarget: { value: "clicked", focus() { focused = true; } } } as Parameters<typeof onButtonClick>[0]);
assert.deepEqual(clicks, ["clicked"]);
assert.equal(focused, true);
assert.equal(buttonRef.current, null);
reject([
  ["title={label}", "title={123}", "TS2322", 0],
  ["ref={buttonRef}", 'ref={"bad"}', "TS2322", 0],
  ["<span>{label}</span>", "{{ nope: true }}", "TS2353", 1],
  ["event.preventDefault()", "event.notAnEventMethod()", "E021", "event.".length],
]);
console.log("PASS React 19: props, ref, children, contextual events, typed DOM handler and SSR");
