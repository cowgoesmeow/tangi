import { createRef, type ReactElement, type ReactNode, type Ref, type MouseEventHandler } from "react";
export const buttonRef = createRef<HTMLButtonElement>();
export interface PanelProps {
  title: string;
  ref?: Ref<HTMLButtonElement>;
  children: ReactNode;
}
// React 19 receives ref as an ordinary function-component prop.
export function Panel({ title, ref, children }: PanelProps): ReactElement {
  return <button ref={ref} title={title}>{children}</button>;
}
export const clicks: string[] = [];
export const onButtonClick: MouseEventHandler<HTMLButtonElement> = event => {
  const target: HTMLButtonElement = event.currentTarget;
  clicks.push(target.value);
  target.focus();
};
