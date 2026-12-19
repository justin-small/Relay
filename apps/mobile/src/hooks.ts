import { useFocusEffect } from "expo-router";
import { useCallback, useEffect, useState } from "react";
import { AppState } from "react-native";

const drafts = new Map<string, string>();

/**
 * Typed words, kept outside the screen: `Screen` makes its page again when the width changes (a Duo folding),
 * and anything typed inside it would go with it.
 */
export function useDraft(key: string): [string, (next: string) => void] {
  const [value, setValue] = useState(() => drafts.get(key) ?? "");
  const set = useCallback(
    (next: string) => {
      drafts.set(key, next);
      setValue(next);
    },
    [key],
  );
  return [value, set];
}

export function clearDrafts(): void {
  drafts.clear();
}

/** Runs `work` now and every `seconds` while this screen is in front and the app is open. */
export function useLive(work: () => Promise<void>, seconds: number) {
  useFocusEffect(
    useCallback(() => repeat(work, seconds), [work, seconds]),
  );
}

/** The same, for something above the screens. */
export function useRepeat(
  work: () => Promise<void>,
  seconds: number,
  on: boolean,
) {
  useEffect(
    () => (on ? repeat(work, seconds) : undefined),
    [work, seconds, on],
  );
}

function repeat(work: () => Promise<void>, seconds: number) {
  let timer: ReturnType<typeof setTimeout> | undefined;
  let stopped = false;
  // The next run is planned when this one ends, so a slow Relay is never asked twice at once.
  const run = async () => {
    clearTimeout(timer);
    if (AppState.currentState === "active") await work();
    if (!stopped) {
      clearTimeout(timer);
      timer = setTimeout(run, seconds * 1000);
    }
  };
  void run();
  return () => {
    stopped = true;
    clearTimeout(timer);
  };
}
