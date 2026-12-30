//! The made-up work of agents in a step: when they ran, which tools they called and what those
//! returned. The same step always gives the same.

use std::time::Duration;

use workflow::{Call, Tokens, Tool, ToolCall};

use super::script::StepScript;

/// A tool, its input, the language of its output and the output.
type Sample = (Tool, &'static str, &'static str, &'static str);

const SAMPLES: [Sample; 8] = [
    (
        Tool::Read,
        "src/Order/Domain/OrderTotal.php",
        "php",
        r"<?php

final class OrderTotal
{
    /** @param list<OrderLine> $lines */
    public function __construct(private array $lines) {}

    public function amount(): Money
    {
        $total = Money::zero('CZK');
        foreach ($this->lines as $line) {
            $total = $total->add($line->price()->multiply($line->quantity()));
        }

        return $total;
    }
}",
    ),
    (
        Tool::Grep,
        "OrderTotal::|->amount\\(\\) in src",
        "text",
        "src/Order/Application/CheckoutHandler.php
  41:  $total = (new OrderTotal($order->lines()))->amount();
src/Order/Application/InvoiceFactory.php
  58:  'total' => $order->total()->amount(),
src/Order/Infrastructure/OrderExporter.php
  23:  $row[] = $order->total()->amount()->format();",
    ),
    (
        Tool::Read,
        "tests/Order/OrderTotalTest.php",
        "php",
        r"<?php

final class OrderTotalTest extends TestCase
{
    public function testSumsLines(): void
    {
        $total = new OrderTotal([
            new OrderLine(Money::czk(100), 2),
            new OrderLine(Money::czk(50), 1),
        ]);

        self::assertEquals(Money::czk(250), $total->amount());
    }
}",
    ),
    (
        Tool::Bash,
        "git log --oneline -5 -- src/Order",
        "text",
        "a41c0de Order: count the discount before tax
77be210 Order: extract OrderTotal
19fd3a8 Order: export orders to CSV
0c8e551 Order: validate the quantity
e02b7f4 Order: add the filter by state",
    ),
    (
        Tool::Grep,
        "function discount in src",
        "text",
        "src/Order/Domain/Discount.php
  17:  public function discount(Money $price): Money
src/Order/Domain/OrderLine.php
  33:  private function discountedPrice(): Money",
    ),
    (
        Tool::Read,
        "src/Order/Domain/Discount.php",
        "php",
        r"<?php

final readonly class Discount
{
    public function __construct(private int $percent) {}

    public function discount(Money $price): Money
    {
        return $price->multiply((100 - $this->percent) / 100);
    }
}",
    ),
    (
        Tool::Bash,
        "vendor/bin/phpunit --filter OrderTotal",
        "text",
        "PHPUnit 12.1

..F                                                    3 / 3 (100%)

1) OrderTotalTest::testCountsDiscount
Failed asserting that 225 matches expected 200.

Tests: 3, Assertions: 3, Failures: 1.",
    ),
    (
        Tool::Read,
        "config/packages/order.yaml",
        "yaml",
        "order:
  currency: CZK
  rounding: half_up
  max_lines: 200",
    ),
];

/// The agent that judges what the others of its step propose.
const CHALLENGER: &str = "challenger";

/// The parts of a duel as shares of the length of the step: proposals, judging, response, closing.
const DUEL: [(f64, f64); 4] = [(0.0, 0.45), (0.45, 0.7), (0.7, 0.86), (0.86, 1.0)];

impl StepScript {
    /// All calls of agents in the whole step, the times are from its start.
    pub fn calls(&self) -> Vec<Call> {
        let turns = self.turns();
        let work: f64 = turns.iter().map(|(_, _, (from, to))| to - from).sum();

        turns
            .into_iter()
            .map(|(agent, round, (from, to))| {
                self.call(agent, round, from, to, (to - from) / work)
            })
            .collect()
    }

    /// Who takes a turn when: the agent, the round and the part of the step.
    fn turns(&self) -> Vec<(usize, usize, (f64, f64))> {
        let [.., last] = self.agents else {
            return Vec::new();
        };
        if last.name != CHALLENGER {
            return (0..self.agents.len())
                .map(|agent| (agent, 0, (0.0, 1.0)))
                .collect();
        }

        // The proposers work at the same time, the last agent judges them and the first one
        // responds.
        let challenger = self.agents.len() - 1;
        (0..challenger)
            .map(|agent| (agent, 0, DUEL[0]))
            .chain([
                (challenger, 1, DUEL[1]),
                (0, 2, DUEL[2]),
                (challenger, 3, DUEL[3]),
            ])
            .collect()
    }

    fn call(
        &self,
        agent: usize,
        round: usize,
        from: f64,
        to: f64,
        share: f64,
    ) -> Call {
        // In place of chance the sum of the characters of the name, so that the result is always
        // the same.
        let seed = self.name.bytes().map(usize::from).sum::<usize>()
            + agent * 5
            + round * 3;
        let length = Duration::from_secs(self.seconds);
        let start = length.mul_f64(from);
        let length = length.mul_f64(to - from);

        // How many it has proposed, agreed with, objected to and accepted.
        let count = 2 + seed % 3;
        let answer = match round {
            0 => [count, 0, 0, 0],
            1 => [0, count - 1, 1, 0],
            2 => [0, 0, 0, 1],
            _ => [0, count, 0, 0],
        };

        let used = if round == 0 {
            4 + seed % 4
        } else {
            1 + seed % 2
        };
        #[expect(
            clippy::cast_precision_loss,
            reason = "there are fewer than ten tools"
        )]
        let number = |count: usize| count as f64;
        let slot = length.div_f64(number(used + 1));
        let mut tools: Vec<_> = (0..used)
            .map(|ix| {
                let (tool, input, language, output) =
                    SAMPLES[(seed + ix) % SAMPLES.len()];
                ToolCall {
                    tool,
                    input: input.to_string(),
                    output: Some(output.to_string()),
                    is_error: false,
                    language: language.to_string(),
                    start: start + slot.mul_f64(number(ix)),
                    // For the rest of the part the agent is thinking.
                    elapsed: slot.mul_f64(0.4 + number((seed + ix * 3) % 5) / 10.0),
                }
            })
            .collect();
        tools.push(ToolCall {
            tool: Tool::StructuredOutput,
            input: "the final answer".to_string(),
            output: Some(to_json(answer)),
            is_error: false,
            language: "json".to_string(),
            start: start + slot.mul_f64(number(used)),
            elapsed: slot.mul_f64(0.9),
        });

        let cost_usd = self.cost_usd * share;
        #[expect(
            clippy::cast_possible_truncation,
            clippy::cast_sign_loss,
            reason = "a price is some dollars and never less than nothing"
        )]
        let tokens = |for_dollar: f64| (cost_usd * for_dollar) as u64;
        Call {
            agent,
            start,
            elapsed: length,
            cost_usd,
            tokens: Tokens {
                input: tokens(60_000.0),
                output: tokens(14_000.0),
                cached: tokens(700_000.0),
            },
            prompt: Some(self.description.to_string()),
            tools,
            is_done: true,
        }
    }
}

/// A call as it looks at the time `ran` from the start of the step. `offset` is the start of the
/// step in the run. `None` when its turn has not come yet.
pub(crate) fn call_after(
    mut call: Call,
    ran: Duration,
    offset: Duration,
) -> Option<Call> {
    let elapsed = ran.checked_sub(call.start).filter(|_| ran > call.start)?;
    call.is_done = elapsed >= call.elapsed;

    if !call.is_done {
        call.cost_usd *= elapsed.div_duration_f64(call.elapsed);
        call.elapsed = elapsed;
        call.tokens = Tokens::default();
        call.tools.retain(|tool| tool.start < ran);
        for tool in &mut call.tools {
            let elapsed = ran.saturating_sub(tool.start);
            if tool.elapsed > elapsed {
                tool.elapsed = elapsed;
                tool.output = None;
            }
        }
    }

    call.start += offset;
    for tool in &mut call.tools {
        tool.start += offset;
    }
    Some(call)
}

fn to_json([proposed, agreed, objected, accepted]: [usize; 4]) -> String {
    format!(
        "{{\n  \"proposed\": {proposed},\n  \"agreed\": {agreed},\n  \"objected\": {objected},\n  \"accepted\": {accepted}\n}}"
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::simulation::script;

    fn all_steps() -> impl Iterator<Item = &'static StepScript> {
        script::all().iter().flat_map(|script| script.steps)
    }

    #[test]
    fn calls_add_up_to_the_cost_of_the_step() {
        for step in all_steps() {
            let cost: f64 = step.calls().iter().map(|call| call.cost_usd).sum();
            assert!((cost - step.cost_usd).abs() < 1e-9, "{}", step.name);
        }
    }

    #[test]
    fn tools_run_one_after_another_within_their_call() {
        // The shares of time are rounded to nanoseconds.
        let rounding = Duration::from_micros(1);
        for step in all_steps() {
            for call in step.calls() {
                let mut free_from = call.start;
                for tool in &call.tools {
                    assert!(tool.start + rounding >= free_from, "{}", step.name);
                    free_from = tool.start + tool.elapsed;
                }
                assert!(free_from <= call.end() + rounding, "{}", step.name);
                assert!(call.end() <= Duration::from_secs(step.seconds) + rounding);
            }
        }
    }

    #[test]
    fn challenger_answers_after_all_proposals() {
        let step = all_steps()
            .find(|step| step.name == "Defect Agent")
            .unwrap();
        let calls = step.calls();
        let agents: Vec<_> = calls.iter().map(|call| call.agent).collect();

        assert_eq!(agents, [0, 1, 2, 3, 0, 3]);
        assert_eq!(calls[0].start, calls[2].start);
        assert!(calls[3].start >= calls[2].end());
    }

    #[test]
    fn unfinished_call_does_not_know_its_future() {
        let step = all_steps()
            .find(|step| step.name == "Defect Agent")
            .unwrap();
        let full = step.calls().remove(0);
        let offset = Duration::from_secs(10);
        let ran = full.tools[1].start + full.tools[1].elapsed / 2;
        let call = call_after(full.clone(), ran, offset).unwrap();

        assert!(!call.is_done);
        assert!(call.cost_usd < full.cost_usd);
        assert_eq!(call.tokens, Tokens::default());
        assert_eq!(call.tools.len(), 2);
        assert!(call.tools[0].output.is_some());
        assert_eq!(call.tools[1].output, None);
        assert_eq!(call.start, offset + full.start);
        assert_eq!(call_after(full, Duration::ZERO, offset), None);
    }
}
