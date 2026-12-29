import type { JSX as SolidJSX } from "solid-js";
import type { HtmlElements } from "./elements";

export namespace JSX {
  type Element = SolidJSX.Element;
  interface ElementChildrenAttribute { children: unknown }
  interface IntrinsicElements extends HtmlElements {}
}
