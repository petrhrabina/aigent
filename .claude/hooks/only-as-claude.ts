// Before a command of the shell: refuses what would write to GitHub, or make a commit, in the name of the
// owner of this computer. Agents do it as aigent-claude[bot], by .githooks/scripts/as-claude.sh.
//
// It is against a mistake and not against a will: a command hidden in a text or in a script is not found.
const COMMITS = ["commit", "cherry-pick", "revert", "rebase", "am", "push"];
const READS = ["list", "view", "status", "diff", "checks", "watch", "download", "verify"];
// `gh` without an object that it could change.
const READ_ONLY = ["search", "status", "help", "browse", "version", "completion"];

/** The commands in a line of the shell, each as its words. Texts and documents in it are left out. */
function commandsOf(line: string): string[][] {
  return line
    .replace(/<<-?\s*(['"]?)(\w+)\1([^\n]*)\n[\s\S]*?\n\s*\2(?=\n|$)/g, "$3\n")
    .replace(/'[^']*'/g, "_")
    .replace(/"(?:\\.|[^"\\])*"/g, "_")
    .replace(/\\\n/g, " ")
    .split(/[\n;|&(){}`]|(?<=^|\s)(?:do|then|else|if|while|until|!)(?=\s)/)
    .map((command) => command.trim().split(/\s+/))
    .map((words) => {
      const first = words.findIndex((word) => !/^(\w+=.*|command|exec|time|env)$/.test(word));
      return first < 0 ? [] : words.slice(first);
    });
}

function isGitWrite(args: string[]): boolean {
  let at = 0;
  while (args[at]?.startsWith("-")) at += ["-C", "-c"].includes(args[at]) ? 2 : 1;
  const rest = args.slice(at + 1);
  if (args[at] === "merge")
    return !rest.some((it) => ["--ff-only", "--no-commit", "--squash", "--abort", "--quit"].includes(it));
  return COMMITS.includes(args[at]) && !rest.some((it) => ["--abort", "--quit", "--dry-run"].includes(it));
}

function isGhWrite(args: string[]): boolean {
  const [what, how] = args;
  if (!what || what.startsWith("-") || READ_ONLY.includes(what)) return false;
  if (what === "api") {
    const at = args.findIndex((it) => /^(-X|--method)/.test(it));
    const method = at < 0 ? undefined : (args[at].match(/^(?:-X|--method=)(.+)/)?.[1] ?? args[at + 1]);
    const hasFields = args.some((it) => /^(-[fF]|--field|--raw-field|--input)/.test(it));
    return method ? method.toUpperCase() !== "GET" : hasFields;
  }
  // The login and the tools on this computer.
  if (["auth", "extension", "config", "alias"].includes(what)) return false;
  return !!how && !how.startsWith("-") && !READS.includes(how);
}

/** A task that pushes and starts a workflow. It can be behind a script that only runs it. */
function isTaskWrite(words: string[]): boolean {
  const at = words.findIndex((word) => /(^|\/)(go-)?task$/.test(word));
  const args = at < 0 || (at > 0 && !/(^|\/)(ba|z)?sh$/.test(words[0])) ? [] : words.slice(at + 1);
  return (
    args.some((it) => /(^|:)mutants:wave$/.test(it)) && !args.some((it) => ["--dry", "-n", "--summary"].includes(it))
  );
}

export function writesAsOwner(line: string): boolean {
  return commandsOf(line).some((words) => {
    const [program, ...args] = words;
    const name = program?.split("/").pop();
    return (name === "git" && isGitWrite(args)) || (name === "gh" && isGhWrite(args)) || isTaskWrite(words);
  });
}

if (import.meta.main) {
  const { tool_input } = await Bun.stdin.json();
  if (writesAsOwner(tool_input.command ?? ""))
    console.log(
      JSON.stringify({
        hookSpecificOutput: {
          hookEventName: "PreToolUse",
          permissionDecision: "deny",
          permissionDecisionReason:
            "This would be done in the name of the user. Agents commit, push and write to GitHub only as aigent-claude[bot]:\n" +
            "sh .githooks/scripts/as-claude.sh git commit … | git push … | gh pr create …\n" +
            "Only the user starts `task test:mutants:wave`.\n" +
            "When the application may not do it, say so to the user. Do not go around it.",
        },
      }),
    );
}
