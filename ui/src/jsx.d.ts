import type * as Primitives from "./primitives";
import type {} from "vite/client";

declare global {
  const Column: typeof Primitives.Column;
  const Panel: typeof Primitives.Panel;
  const Text: typeof Primitives.Text;
  const Button: typeof Primitives.Button;
  const Image: typeof Primitives.Image;
  const Scroll: typeof Primitives.Scroll;
  const List: typeof Primitives.List;
}
