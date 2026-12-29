import { createSignal } from "solid-js";

export function Counter() {
  const [count, setCount] = createSignal(0);
  return (
    <Column>
      <Text>Count: {count()}</Text>
      <Button onClick={() => setCount(value => value + 1)}>Increment</Button>
    </Column>
  );
}
