import { createRenderer } from "solid-js/universal";
import { html, type LayoutStyle, type Tone } from "./elements";
type Handle = { readonly id: number; readonly __nativeHandle: unique symbol };
type Node = {
  handle: Handle;
  text: boolean;
  scroll?: boolean;
  parent?: Node;
  children: Node[];
  defaultSize?: number;
  size?: number;
  fontSize?: number;
  onClick?: () => void;
  onRange?: (start: number, end: number) => void;
};
type Host = {
  readAsset(url: string): Uint8Array;
  readTextAsset(url: string): string;
  create(kind: string): Handle;
  insert(parent: Handle, node: Handle, index: number): void;
  remove(parent: Handle, index: number): void;
  text(node: Handle, value: string): void;
  fontSize(node: Handle, value?: number): void;
  font(node: Handle, value?: string): void;
  lineHeight(node: Handle, value?: number): void;
  maxLines(node: Handle, value?: number): void;
  list(node: Handle, count: number, rowHeight: number): void;
  tone(node: Handle, value?: Tone): void;
  image(node: Handle, value?: string): void;
  imageWidth(node: Handle, value?: number): void;
  imageHeight(node: Handle, value?: number): void;
  imageFit(node: Handle, value?: string): void;
  scrollHeight(node: Handle, value?: number): void;
  scrollbar(node: Handle, value?: boolean): void;
  smoothWheel(node: Handle, value?: boolean): void;
  wheelLineHeight(node: Handle, value?: number): void;
  alt(node: Handle, value?: string): void;
  layout(node: Handle, value?: LayoutStyle): void;
};

declare global {
  var __shobuiHost: Host;
  var __shobuiRoot: Handle;
  var __shobuiClick: (id: number) => void;
  var __shobuiRanges: (updates: [number, number, number][]) => void;
}

const host = globalThis.__shobuiHost;
export const readAsset = (url: string): Uint8Array => host.readAsset(url);
export const readTextAsset = (url: string): string => host.readTextAsset(url);
export const root: Node = { handle: globalThis.__shobuiRoot, text: false, children: [] };
const mounted = new Map([[root.handle.id, root]]);

function setMounted(node: Node, attached: boolean) {
  if (attached) mounted.set(node.handle.id, node);
  else mounted.delete(node.handle.id);
  for (const child of node.children) setMounted(child, attached);
}

function removeNode(parent: Node, node: Node) {
  const index = parent.children.indexOf(node);
  if (index === -1) return;
  host.remove(parent.handle, index);
  if (mounted.has(parent.handle.id)) setMounted(node, false);
  parent.children.splice(index, 1);
  node.parent = undefined;
}

export const {
  render, insert, createElement, createTextNode, insertNode, setProp,
  spread, effect, memo, createComponent, mergeProps, use,
} = createRenderer<Node>({
  createElement(kind) {
    const alias: { tag: string; size?: number } | undefined = Object.prototype.hasOwnProperty.call(html, kind)
      ? html[kind as keyof typeof html]
      : undefined;
    const tag = alias?.tag ?? kind;
    const handle = host.create(tag);
    if (alias?.size !== undefined) host.fontSize(handle, alias.size * 8);
    return { handle, text: false, children: [], defaultSize: alias?.size, scroll: tag === "ui-scroll" };
  },
  createTextNode(value) {
    const handle = host.create("#text");
    host.text(handle, String(value));
    return { handle, text: true, children: [] };
  },
  isTextNode: node => node.text,
  replaceText: (node, value) => host.text(node.handle, String(value)),
  insertNode(parent, node, anchor) {
    if (node === anchor) return;
    if (node.parent) removeNode(node.parent, node);
    const index = anchor ? parent.children.indexOf(anchor) : -1;
    const at = index === -1 ? parent.children.length : index;
    host.insert(parent.handle, node.handle, at);
    parent.children.splice(at, 0, node);
    node.parent = parent;
    if (mounted.has(parent.handle.id)) setMounted(node, true);
  },
  removeNode,
  setProperty(node, name, value) {
    switch (name) {
      case "size":
      case "fontSize": {
        node[name] = value as number | undefined;
        host.fontSize(node.handle, node.fontSize ?? (node.size ?? node.defaultSize ?? 2) * 8);
        break;
      }
      case "font": host.font(node.handle, value as string | undefined); break;
      case "lineHeight": host.lineHeight(node.handle, value as number | undefined); break;
      case "maxLines": host.maxLines(node.handle, value as number | undefined); break;
      case "src": host.image(node.handle, value as string | undefined); break;
      case "alt": host.alt(node.handle, value as string | undefined); break;
      case "width": host.imageWidth(node.handle, value as number | undefined); break;
      case "height": {
        if (node.scroll) host.scrollHeight(node.handle, value as number | undefined);
        else host.imageHeight(node.handle, value as number | undefined);
        break;
      }
      case "scrollbar": host.scrollbar(node.handle, value as boolean | undefined); break;
      case "smoothWheel": host.smoothWheel(node.handle, value as boolean | undefined); break;
      case "wheelLineHeight": host.wheelLineHeight(node.handle, value as number | undefined); break;
      case "objectFit": host.imageFit(node.handle, value as string | undefined); break;
      case "tone": host.tone(node.handle, value as Tone | undefined); break;
      case "style": host.layout(node.handle, value as LayoutStyle | undefined); break;
      case "onClick": node.onClick = value as (() => void) | undefined; break;
    }
  },
  getParentNode: node => node.parent,
  getFirstChild: node => node.children[0],
  getNextSibling(node) {
    const siblings = node.parent?.children;
    return siblings?.[siblings.indexOf(node) + 1];
  },
});

export function setList(node: Node, count: number, height: number, onRange: NonNullable<Node["onRange"]>) {
  if (!Number.isFinite(height) || height < 1 || height > 4096) throw new RangeError("List rowHeight must be 1–4096");
  node.onRange = onRange;
  host.list(node.handle, count, height);
}

// IDs survive moves. Detached targets are ignored instead of retargeting by position.
globalThis.__shobuiClick = id => {
  const node = mounted.get(id);
  node?.onClick?.();
};
globalThis.__shobuiRanges = updates => {
  for (const [id, start, end] of updates) mounted.get(id)?.onRange?.(start, end);
};
