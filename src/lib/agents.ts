// The programs that can write a commit message (src-tauri/src/agent.rs).

export const AGENTS = [
  { id: "claude", name: "Claude Code" },
  { id: "codex", name: "Codex" },
  { id: "copilot", name: "GitHub Copilot CLI" },
  { id: "opencode", name: "OpenCode" },
];

export const STYLES = [
  { id: "repo", name: "Like the latest commits" },
  { id: "conventional", name: "Conventional Commits" },
  { id: "gitmoji", name: "Gitmoji" },
  { id: "short", name: "Just one line" },
];

/** What to call the one that's chosen: its name, or a custom command's program. */
export function agentName(id: string, command: string): string {
  return AGENTS.find((a) => a.id === id)?.name ?? (command.trim().split(/\s+/)[0]?.split(/[\\/]/).pop() || "your command");
}
