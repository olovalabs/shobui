import type { JSX } from "solid-js";

export type Tone = "normal" | "muted" | "accent" | "alternate";
type Children = { children?: JSX.Element };
type FontProps = { font?: string; fontSize?: number };
type ParagraphProps = { lineHeight?: number; maxLines?: number };

type Length = number | `${number}%` | `${number}px`;
type Dimension = Length | "auto";
type Align = "start" | "end" | "flex-start" | "flex-end" | "center" | "stretch";
type Distribution = Align | "space-between" | "space-around" | "space-evenly" | "normal";

/** Native layout styles use logical pixels or percentages. */
export interface LayoutStyle {
  display?: "flex" | "grid" | "none";
  flexDirection?: "row" | "column" | "row-reverse" | "column-reverse";
  flexWrap?: "nowrap" | "wrap" | "wrap-reverse";
  flex?: number;
  flexGrow?: number;
  flexShrink?: number;
  flexBasis?: Dimension;
  width?: Dimension;
  height?: Dimension;
  minWidth?: Dimension;
  minHeight?: Dimension;
  maxWidth?: Dimension;
  maxHeight?: Dimension;
  aspectRatio?: number;
  alignItems?: Align | "baseline";
  alignSelf?: Align | "baseline" | "auto";
  alignContent?: Distribution;
  justifyContent?: Distribution;
  gap?: Length;
  rowGap?: Length;
  columnGap?: Length;
  padding?: Length;
  paddingTop?: Length;
  paddingRight?: Length;
  paddingBottom?: Length;
  paddingLeft?: Length;
  margin?: Dimension;
  marginTop?: Dimension;
  marginRight?: Dimension;
  marginBottom?: Dimension;
  marginLeft?: Dimension;
  position?: "relative" | "absolute";
  top?: Dimension;
  right?: Dimension;
  bottom?: Dimension;
  left?: Dimension;
  /** Column/row count, track sizes (e.g. "120px 1fr"), or "repeat(3, 1fr)". */
  gridTemplateColumns?: number | string;
  gridTemplateRows?: number | string;
  gridColumn?: number | string;
  gridRow?: number | string;
}
type Styled = { style?: LayoutStyle };

export interface NativeProps {
  "ui-column": Children & Styled;
  "ui-panel": Children & Styled & { tone?: Tone };
  "ui-text": Children & Styled & FontProps & ParagraphProps & { tone?: Tone; size?: number };
  "ui-button": Children & Styled & FontProps & { onClick?: () => void };
  "ui-image": Styled & { src: string; alt?: string; width?: number; height?: number; objectFit?: "contain" | "cover" | "fill" };
  "ui-scroll": Children & Styled & { height?: number; scrollbar?: boolean; smoothWheel?: boolean; wheelLineHeight?: number };
}

export const builtins = {
  Column: "ui-column",
  Panel: "ui-panel",
  Text: "ui-text",
  Button: "ui-button",
  Image: "ui-image",
  Scroll: "ui-scroll",
} as const satisfies Record<string, keyof NativeProps>;

export const html = {
  div: { tag: "ui-column" },
  main: { tag: "ui-column" },
  section: { tag: "ui-column" },
  article: { tag: "ui-column" },
  header: { tag: "ui-column" },
  footer: { tag: "ui-column" },
  aside: { tag: "ui-column" },
  nav: { tag: "ui-column" },
  p: { tag: "ui-text" },
  span: { tag: "ui-text" },
  h1: { tag: "ui-text", size: 3 },
  h2: { tag: "ui-text", size: 2.5 },
  h3: { tag: "ui-text", size: 2 },
  h4: { tag: "ui-text", size: 1.75 },
  h5: { tag: "ui-text", size: 1.5 },
  h6: { tag: "ui-text", size: 1.25 },
  button: { tag: "ui-button" },
  img: { tag: "ui-image" },
} as const satisfies Record<string, { tag: keyof NativeProps; size?: number }>;

export type HtmlElements = { [Tag in keyof typeof html]: NativeProps[(typeof html)[Tag]["tag"]] };