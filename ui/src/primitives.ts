import type { Component } from "solid-js";
import { builtins, type NativeProps } from "./elements";
import { createElement, spread } from "./renderer";

export { List } from "./list";
export type { LayoutStyle } from "./elements";
export { readAsset, readTextAsset } from "./renderer";

function primitive<Tag extends keyof NativeProps>(tag: Tag): Component<NativeProps[Tag]> {
  return props => {
    const node = createElement(tag);
    spread(node, props);
    return node;
  };
}

export const Column = primitive(builtins.Column);
export const Panel = primitive(builtins.Panel);
export const Text = primitive(builtins.Text);
export const Button = primitive(builtins.Button);
export const Image = primitive(builtins.Image);
export const Scroll = primitive(builtins.Scroll);
