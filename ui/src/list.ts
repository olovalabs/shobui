import { batch, createRenderEffect, createRoot, createSignal, getOwner, onCleanup, type Accessor, type JSX, type Setter } from "solid-js";
import { createElement, insert, insertNode, setList } from "./renderer";

export interface ListProps<T> {
  each: readonly T[];
  rowHeight: number;
  children: (item: Accessor<T>, index: Accessor<number>) => JSX.Element;
}

/** Fixed-height, vertically recycled cells. Keep per-item state in `each`, not inside a cell. */
export function List<T>(props: ListProps<T>): JSX.Element {
  const node = createElement("ui-list");
  const owner = getOwner();
  const pool: { item: Setter<T>; index: Setter<number> }[] = [];
  let range = [0, 0];
  const disposers: (() => void)[] = [];
  onCleanup(() => disposers.forEach(dispose => dispose()));

  function bind(start: number, end: number, items = props.each) {
    range = [start, end];
    // A capacity increase is only needed when the viewport shows more rows.
    // While scrolling, the modulo mapping keeps overlapping cells on the same item.
    const capacity = Math.max(pool.length, end - start);
    if (capacity === 0) return;
    const firstSlot = start % capacity;
    batch(() => {
      for (let slot = 0; slot < capacity; slot++) {
        const index = start + (slot - firstSlot + capacity) % capacity;
        if (slot < pool.length) {
          if (index < end) {
            pool[slot].index(index);
            pool[slot].item(() => items[index]);
          }
        } else {
          createRoot(dispose => {
            disposers.push(dispose);
            const [at, setAt] = createSignal(index);
            const [item, setItem] = createSignal<T>(items[index]);
            pool.push({ item: setItem, index: setAt });
            const cell = createElement("ui-column");
            insert(cell, props.children(item, at));
            insertNode(node, cell);
          }, owner ?? undefined);
        }
      }
    });
  }

  createRenderEffect(() => {
    const items = props.each;
    const start = Math.min(items.length, range[0]);
    bind(start, Math.min(items.length, range[1]), items);
    setList(node, items.length, props.rowHeight, bind);
  });
  return node;
}
