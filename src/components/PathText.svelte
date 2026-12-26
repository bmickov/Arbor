<script lang="ts">
  // A path on one line. Short of room, its folders give way
  // ("src/lib/co…/file.ts"), not the file's name.
  import { IS_WINDOWS } from "../lib/platform";
  let { path }: { path: string } = $props();
  const cut = $derived(Math.max(path.lastIndexOf("/"), IS_WINDOWS ? path.lastIndexOf("\\") : -1));
</script>

<span class="pt" title={path}>{#if cut > 0}<span class="d" class:long={cut > 3}>{path.slice(0, cut)}</span>{/if}<span class="b">{path.slice(Math.max(cut, 0))}</span></span>

<style>
  .pt { display: inline-flex; min-width: 0; max-width: 100%; white-space: nowrap; }
  .d, .b { overflow: hidden; text-overflow: ellipsis; }
  .d { flex: 0 1 auto; min-width: 0; }
  /* Room for the "…" that says there are some. */
  .d.long { min-width: 1em; }
  .b { flex: none; max-width: 100%; }
</style>
