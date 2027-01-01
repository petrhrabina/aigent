import { expect, test } from "bun:test";

import { writesAsOwner } from "./only-as-claude";

test.each([
  "git commit -m x",
  "git add a && git commit -q -F message",
  "cd /a; git -C /b -c user.name=x push origin next",
  "for i in 1 2; do git push; done",
  "GIT_EDITOR=true git rebase main",
  "git merge topic",
  "gh pr create --title x",
  "gh workflow run ci.yml",
  "x=$(gh pr comment 1 --body x)",
  "gh api repos/a/b/pulls -f title=x",
  "gh api -X DELETE repos/a/b",
  "gh api --method PUT repos/a/b",
  "task test:mutants:wave",
  "cd /a && SIZE=300 task -y test:mutants:wave SIZE=300",
  "sh .githooks/scripts/as-claude.sh task test:mutants:wave",
])("refuses %s", (line) => expect(writesAsOwner(line)).toBe(true));

test.each([
  "sh .githooks/scripts/as-claude.sh git commit -q -F message",
  'sh "$TMPDIR/as-claude.sh" gh pr create --title x',
  "git status && git log --grep commit",
  "git merge -q --ff-only next",
  "git rebase --abort",
  "echo 'git push' && grep \"git commit\" a.md",
  "cat > a.md <<'E'\ngit commit -m x\nE\ngit status",
  "gh run list --branch next -L 3",
  "gh pr view 68 --json state",
  "gh api repos/a/b/rulesets -q .",
  "gh api -X GET search/code -f q=x",
  "gh auth status",
  "task --dry test:mutants:wave",
  "task test:mutants:wave --summary",
  "task test:mutants -- -p buffer",
  "git grep -n task test:mutants:wave",
])("allows %s", (line) => expect(writesAsOwner(line)).toBe(false));
