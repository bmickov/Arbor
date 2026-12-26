<script lang="ts" module>
  import type { Component } from "svelte";

  // Screens most sessions never open load on first use, so starting Arbor
  // parses less. They're also loaded in the background shortly after
  // startup (warmUp), so even the first open is instant.
  const SCREENS = {
    review: () => import("./BranchesReview.svelte"),
    reflog: () => import("./ReflogView.svelte"),
    compare: () => import("./CompareView.svelte"),
    browse: () => import("./BrowseView.svelte"),
    fileHistory: () => import("./FileHistory.svelte"),
    prefs: () => import("./Preferences.svelte"),
    pull: () => import("./PullDialog.svelte"),
    repoSettings: () => import("./RepoSettings.svelte"),
  } satisfies Record<string, () => Promise<{ default: Component<any> }>>;
  export type Screen = keyof typeof SCREENS;

  const loaded = new Map<Screen, Component<any>>();
  function load(name: Screen) {
    return SCREENS[name]().then((m) => {
      loaded.set(name, m.default as Component<any>);
      return m.default as Component<any>;
    });
  }

  /** Load every screen in the background, one after another. */
  export async function warmUp() {
    for (const name of Object.keys(SCREENS) as Screen[]) if (!loaded.has(name)) await load(name).catch(() => {});
  }
</script>

<script lang="ts">
  let { name, ...rest }: { name: Screen; [prop: string]: unknown } = $props();
  // svelte-ignore state_referenced_locally
  let C = $state<Component<any> | null>(loaded.get(name) ?? null);
  // svelte-ignore state_referenced_locally
  if (!C) load(name).then((c) => (C = c));
</script>

{#if C}<C {...rest} />{/if}
