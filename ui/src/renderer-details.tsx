import { readTextAsset } from "@shobui/ui";
import raster from "./landscape.png";
import infoUrl from "./renderer-info.json?url";

const info: { description: string } = JSON.parse(readTextAsset(infoUrl));
const scrollRows = Array.from({ length: 40 }, (_, i) => i + 1);

export function RendererDetails() {
  return (
    <Panel tone="alternate">
      <Text fontSize={18}>Renderer details</Text>
      <Text tone="muted">{info.description}</Text>
      <Image src={raster} width={160} height={42} alt="Raster image sample" />
      <Text>Nested scroll demo</Text>
      <Scroll height={180} smoothWheel wheelLineHeight={42}>
        <List each={scrollRows} rowHeight={48}>{row => (
          <Panel tone="normal"><Text maxLines={1}>Nested row {row()}</Text></Panel>
        )}</List>
      </Scroll>
      <Text fontSize={18}>Taffy layout</Text>
      <Column style={{ flexDirection: "row", flexWrap: "wrap", gap: 8 }}>
        <Panel style={{ padding: 8, minWidth: 180, flex: 1 }}><Text>Flexible row</Text></Panel>
        <Panel style={{ padding: 8, minWidth: 180, flex: 1 }}><Text>Wraps when narrow</Text></Panel>
      </Column>
      <Column style={{ display: "grid", gridTemplateColumns: "1fr 2fr", gap: 8 }}>
        <Panel style={{ padding: 8 }}><Text>One share</Text></Panel>
        <Panel style={{ padding: 8 }}><Text>Two shares</Text></Panel>
      </Column>
    </Panel>
  );
}
