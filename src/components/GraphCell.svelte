<script lang="ts">
  import type { GraphRow } from "../lib/api";
  import { laneVar } from "../lib/format";

  let { g, h, lane, lanes, head = false, merge = false }: {
    g: GraphRow; h: number; lane: number; lanes: number; head?: boolean; merge?: boolean;
  } = $props();

  const pad = 6;
  const x = (i: number) => pad + i * lane + lane / 2;
  const cy = $derived(h / 2);

  // A line to a lane past the last one drawn runs off the edge instead.
  const edge = (i: number) => (i >= lanes ? lanes - 0.3 : i);

  function path(s: [number, number, number, number]): string {
    const [a, b, part] = s;
    const x1 = x(edge(a)), x2 = x(edge(b));
    if (part === 0) return `M${x1} 0V${h}`;
    if (part === 1) return a === b ? `M${x1} 0V${cy}` : `M${x1} 0C${x1} ${cy * 0.9} ${x2} ${cy * 0.1} ${x2} ${cy}`;
    return a === b ? `M${x1} ${cy}V${h}` : `M${x1} ${cy}C${x1} ${cy + cy * 0.9} ${x2} ${cy + cy * 0.1} ${x2} ${h}`;
  }

  // One path for each colour rather than one a line: a screen of history
  // has hundreds of them.
  const paths = $derived.by(() => {
    const by = new Map<string, string>();
    for (const s of g.segs) {
      if (s[0] >= lanes && s[1] >= lanes) continue;
      const c = laneVar(s[3]);
      by.set(c, (by.get(c) ?? "") + path(s));
    }
    return [...by];
  });
</script>

<svg width={pad * 2 + lanes * lane} height={h} aria-hidden="true">
  {#each paths as [colour, d]}
    <path {d} stroke={colour} />
  {/each}
  {#if g.col < lanes}
    {#if merge}
      <circle cx={x(g.col)} cy={cy} r="2.6" fill={laneVar(g.color)} />
    {:else}
      <circle cx={x(g.col)} cy={cy} r={head ? 4.5 : 3.6} class:head fill={head ? laneVar(g.color) : "var(--surface)"} stroke={laneVar(g.color)} />
    {/if}
  {/if}
</svg>

<style>
  svg { display: block; flex: none; overflow: visible; }
  path { fill: none; stroke-width: 2; stroke-linecap: round; }
  circle { stroke-width: 2; }
  circle.head { stroke: var(--surface); stroke-width: 1.5; }
</style>
