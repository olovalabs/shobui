import { createComponent, createSignal, type Component } from "solid-js";
import { Counter } from "./counter";
import { render, root } from "./renderer";
import landscape from "./landscape.svg";

const topics = ["Native window", "GPU drawing", "OpenType text", "Remote images", "Vector images", "Recycled cells"];
const rows = Array.from({ length: 1000 }, (_, i) => `${i + 1}  /  ${topics[i % topics.length]}`);

function App() {
  const [info, setInfo] = createSignal<Component>();
  const [infoLabel, setInfoLabel] = createSignal("Show renderer details");
  async function openInfo() {
    if (info()) return;
    setInfoLabel("Loading details");
    try {
      const { RendererDetails } = await import("./renderer-details");
      setInfo(() => RendererDetails);
      setInfoLabel("Details loaded");
    } catch {
      setInfoLabel("Could not load details. Retry");
    }
  }
  function details() {
    const component = info();
    return component && createComponent(component, {});
  }
  return (
    <main>
      <Panel tone="accent">
        <Text tone="accent" fontSize={13}>SHOBUI / RENDERER PREVIEW</Text>
        <Text fontSize={32}>Hello, world!</Text>
        <Counter />
        <p fontSize={15} lineHeight={23} tone="muted">
          A native window with scalable text and crisp vector images.
          {"\n"}Scroll to explore 1,000 rows backed by a small pool of recycled cells.
        </p>
      </Panel>
      <Image src={landscape} alt="Mountain landscape" height={150} objectFit="cover" />
      <Button onClick={() => void openInfo()}>{infoLabel()}</Button>
      {details()}
      <Text fontSize={18}>Rendering features</Text>
      <List each={rows} rowHeight={64}>{(title, index) => (
        <Panel tone={index() % 2 === 0 ? "normal" : "alternate"}>
          <Text maxLines={1}>{title()}</Text>
        </Panel>
      )}</List>
    </main>
  );
}

render(App, root);
