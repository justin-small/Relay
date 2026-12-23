import { Text, VStack } from "@expo/ui/swift-ui";
import { font, foregroundStyle, padding } from "@expo/ui/swift-ui/modifiers";
import { createLiveActivity, type LiveActivityEnvironment } from "expo-widgets";

// "Your camera is live" on the lock screen and in the Dynamic Island.

type Props = { camera: number };

function layout(props: Props, environment: LiveActivityEnvironment) {
  "widget";
  // Past its stale date nothing has confirmed it: say so rather than go on claiming it.
  const word = environment.isStale ? "No tally" : "ON AIR";
  const colour = environment.isStale ? "#8E8E93" : "#FF453A";
  return {
    banner: (
      <VStack modifiers={[padding({ all: 16 })]}>
        <Text modifiers={[font({ size: 28, weight: "bold" }), foregroundStyle(colour)]}>{word}</Text>
        <Text>{`Camera ${props.camera}`}</Text>
      </VStack>
    ),
    compactLeading: <Text modifiers={[font({ weight: "bold" }), foregroundStyle(colour)]}>{word}</Text>,
    compactTrailing: <Text>{`Cam ${props.camera}`}</Text>,
    minimal: <Text modifiers={[font({ weight: "bold" }), foregroundStyle(colour)]}>{`${props.camera}`}</Text>,
  };
}

const activity = createLiveActivity<Props>("OnAir", layout);

/** How long one update is believed for, and how often it is renewed. */
const BELIEVED_MS = 10_000;
const RENEW_MS = 5000;
let renewed = 0;
let shown = 0;

export async function showOnAir(camera: number): Promise<void> {
  if (shown === camera && Date.now() - renewed < RENEW_MS) return;
  shown = camera;
  renewed = Date.now();
  const stale = new Date(renewed + BELIEVED_MS);
  const [live] = activity.getInstances();
  if (live) await live.update({ camera }, stale);
  else activity.start({ camera }, "relaycrew://tally", stale);
}

export async function endOnAir(): Promise<void> {
  shown = 0;
  await Promise.all(activity.getInstances().map((live) => live.end("immediate")));
}
