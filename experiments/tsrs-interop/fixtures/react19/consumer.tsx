import { view, button, prevent } from "./.tangi/main.d.tg";
import { Panel, buttonRef } from "./sdk";
import type { JSX, MouseEvent, ReactNode } from "react";
type Equal<A, B> = (<T>() => T extends A ? 1 : 2) extends (<T>() => T extends B ? 1 : 2) ? true : false;
type Assert<T extends true> = T;
type View = Assert<Equal<typeof view, (label: string) => JSX.Element>>;
type Button = Assert<Equal<typeof button, () => JSX.Element>>;
type Prevent = Assert<Equal<typeof prevent, () => JSX.Element>>;
const child: ReactNode = <span>child</span>;
const panel = <Panel title="ok" ref={buttonRef}>{child}</Panel>;
const native = <button onClick={event => {
  const exact: Assert<Equal<typeof event, MouseEvent<HTMLButtonElement>>> = true;
  event.currentTarget.focus();
  // @ts-expect-error Button targets do not expose href.
  event.currentTarget.href;
}} />;
// @ts-expect-error title is required.
const missing = <Panel>child</Panel>;
// @ts-expect-error title must be a string.
const props = <Panel title={123}>child</Panel>;
// @ts-expect-error children must be renderable.
const children = <Panel title="bad">{{ nope: true }}</Panel>;
// @ts-expect-error ref must target a button.
const ref = <Panel title="bad" ref={{ current: document.createElement("input") }}>child</Panel>;
// @ts-expect-error emitted function preserves its string argument.
view(123);
// @ts-expect-error Emitted zero-argument components reject extraneous props.
button({ title: "bad" });
// @ts-expect-error Contextual event wrapper remains a zero-argument component.
prevent("bad");
void [panel, native];
