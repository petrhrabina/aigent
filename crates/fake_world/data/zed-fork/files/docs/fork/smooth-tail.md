---
title: Smooth Scroll of an Answer - Zed fork
description: The conversation glides to its new end while the agent answers.
---

# Smooth Scroll of an Answer

While the agent answers, the conversation glides up. In upstream it jumps by the height of each new line.

## Behavior {#behavior}

- The movement applies only while the agent generates and the panel follows the end of the conversation.
- A new line slides out above the generating indicator. The indicator does not move.
- One line settles in about 0.3 s. In a fast answer the text moves continuously, a few lines behind the end. The delay is at most half of the panel.
- A manual scroll stops the movement.
- With `reduce_motion`, the panel jumps as in upstream.
- The movement has no setting. The constant `STIFFNESS` sets the speed.

## Code {#code}

- `crates/agent_ui/src/conversation_view/thread_view/smooth_tail.rs`: the elements around the list and its entries, and the spring.
- Hooks: `git grep -n "// fork: smooth tail"`.

`ListState` still keeps the end of the list at the bottom. The fork elements draw the entries lower by the distance that the content grew, and the spring takes this distance to zero. The list gets the same distance as additional height, thus no gap shows at the top. In the first frame of a growth, the list does not have this height yet, thus a gap can show at the top for one frame.

## Tests {#tests}

`task test:agent_ui -- smooth_tail` checks the size of each step, a steady answer, the top edge, a manual scroll, `reduce_motion` and the full agent panel.
