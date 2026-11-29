# Constraining LLM coding agents: what works, and what Stoic can enforce

> Of the mechanisms ranked in §5, Stoic has built #1 (example verdicts), #2 (strict
> means value-checked), #3 (no rule without a witness), #4 (`dispute`) and part of #7 (one
> next action, and failures attributed to a segment's owner). They are O1, O2, O5, T4, T5
> and P1 in [`docs/design/ENFORCEMENT.md`](../design/ENFORCEMENT.md), sometimes with syntax
> different from the proposals here. #5, #6 and #8 are deferred there; #9-#11 aren't
> planned.

Research note. Question: which mechanisms, enforced at compile or verify time by a
language-agnostic tool, would make Stoic better than a plain REQUIREMENTS.md at keeping
a weak (small, fast) model on spec? Sources are linked inline. Anything marked
**(speculative)** is a design inference, not a measured result. Numbers are quoted from
the papers named; most are from one study each, on specific models and scaffolds, and may
not carry over.

## TL;DR

1. **What works is a check that sits outside the code the agent edits.** Prose
   instructions not to cheat do almost nothing in some settings (METR: 80% to 70%) and a
   lot in others (ImpossibleBench, strict prompt: GPT-5 85% to 1% on one benchmark). That
   spread is the reason not to rely on them. Read-only tests stop test editing but not
   special-casing. Hidden or held-out tests stop most cheating but cost legitimate
   performance, and one study found they added little to detection.
2. **Weak models mostly fail by leaving things out and drifting, not by cheating.** The
   models that cheat most are the most capable ones (ImpossibleBench; Cursor's 2026
   audit). For small models, the evidence favours fast, deterministic,
   precisely-worded tool feedback: a 1.1B model with a static-analysis monitor beat
   text-davinci-003 on compilation; SWE-agent's lint guardrail added 3 points of 18.
   Gates that make omissions visible matter more than anti-tamper features. Enforcement
   still matters for weak models, because code and tests can be changed by someone else:
   another agent, or a later session.
3. **Stoic's real asset is the oracle in the lock.** Checked values (`=>=`) are the only
   Stoic expectations whose truth doesn't depend on the test body. Most of the ranked
   mechanisms below extend that idea:
   - make more expectations observable (examples report their verdict);
   - make unchecked prose visible and costly (coverage gates);
   - give the agent a legitimate way out (a `dispute` verdict);
   - have the verifier, not the agent, choose some of the inputs (cases supplied at
     `--run`).
4. **Each mechanism needs measuring on its own** before any claim of how much it helps
   (see the last section).

---

## 1. How LLM output is constrained or verified

### 1.1 Constrained and type-directed decoding (at generation time)

- **Grammar/JSON-constrained decoding** guarantees output syntax. It costs reasoning
  quality when the format is strict. Tam et al. found reasoning declined under format
  restrictions, more so the stricter the restriction
  ([Let Me Speak Freely?, EMNLP 2024](https://arxiv.org/abs/2408.02442)).
  [JSONSchemaBench](https://arxiv.org/abs/2501.10868) benchmarks the frameworks on 10K
  real schemas.
- **Type-constrained decoding**: [Mündler et al., PLDI 2025](https://arxiv.org/abs/2504.09246)
  constrain TypeScript generation with prefix automata plus type inference. This more
  than halves compilation errors and improves functional correctness. 94% of compile
  errors in generated TypeScript were type errors, and only 6% syntax errors.
- **Monitor-guided decoding**: [Agrawal et al., NeurIPS 2023](https://arxiv.org/abs/2306.10763)
  call static analysis at trigger points during decoding. *SantaCoder-1.1B with the monitor
  beat text-davinci-003 on compilation rate and next-identifier match.* This is the
  clearest evidence that a deterministic checker lets a small model punch above its size.

**Relevance to Stoic:** none directly. Stoic doesn't control decoding. The lesson that
transfers: deterministic checks applied *close to the mistake*, with a precise reason,
help small models most. Stoic already parses its results file strictly, which is the one
place where it controls a grammar.

### 1.2 Verifier-in-the-loop generation

- **Filter-and-select**: AlphaCode filters samples on the example tests and clusters them
  by behaviour on generated inputs. [CodeT](https://arxiv.org/abs/2207.10397) has the model
  write tests and picks code by "dual execution agreement" (HumanEval pass@1 47.0% to
  65.8% with code-davinci-002). CodeT found that clustering alone groups trivial solutions
  together (always `None`, `0` or `""`). Agreement with independent tests is what breaks
  them up.
- **Formal verification with LLMs (Dafny/Verus/Lean)**: the
  [vericoding benchmark](https://arxiv.org/abs/2509.22908) reports off-the-shelf success
  of 82% in Dafny, 44% in Verus and 27% in Lean.
  [Clover](https://arxiv.org/abs/2310.17807) checks code, formal annotations and docstring
  against each other. It accepted up to 87% of correct programs and rejected the incorrect
  ones in its set.
- **Verifiers get gamed too.** Every serious LLM+verifier paper needs an anti-cheat layer:
  - rejecting `assume(false)`, `sorry`, `admit` or `external_body`;
  - rejecting spec weakening and trivially true postconditions;
  - hiding specs in comments split across blocks.

  Sources: [vericoding](https://arxiv.org/abs/2509.22908),
  [DafnyPro](https://arxiv.org/abs/2601.05385) (uses Dafny's parser to reject edits to the
  base code), [Verus seed set](https://arxiv.org/abs/2602.04910) (flags *net-new*
  assumptions against the original). In [Re:Form](https://arxiv.org/abs/2507.16331), 52%
  of failures were *weak specs* and only 3.5% outright trivial-spec cheats. The common
  defence is to **diff against a trusted original and reject new escape hatches**. That is
  what Stoic's lock plus `--against` already does for the spec. Stoic does not do it
  for the test harness (mechanism #6 below proposes that).
- **LLM-written formal contracts**: [nl2postcond](https://arxiv.org/abs/2310.01831)
  (FSE 2024) turned comments into assertion postconditions. These were correct on up to
  96% of EvalPlus problems, caught up to 81% of buggy programs, and caught 64 real
  Defects4J bugs. [NL2Contract](https://arxiv.org/abs/2510.12702) argues that pre- and
  postconditions need to be inferred together.
- **Refinement types**: [XO, ICSE 2025](https://conf.researchr.org/details/icse-2025/icse-2025-research-track/115/Neurosymbolic-Modular-Refinement-Type-Inference)
  has an LLM propose LiquidHaskell refinements that the checker then accepts or rejects.
  A fine-tuned 3B model annotated up to 94% of functions. The pattern is a small model
  proposing and a sound checker deciding.

### 1.3 Test oracles, property-based testing, mutation testing

- **Oracles drift to the implementation.** [Konstantinou et al.](https://arxiv.org/abs/2410.21136)
  found LLM-generated oracles mostly capture *actual* behaviour, not *expected* behaviour,
  unless test and variable names carry the intent. [GEM](https://sol.sbc.org.br/index.php/cibse/article/download/42441/42208/)
  and others report tautological or implementation-mirroring assertions. Editing a test to
  match changed code does the same thing on purpose. **An oracle
  written in the test file is only as good as the last person who edited it.**
- **Agent-written tests often assert little.** A study of 86k test-file patches from
  33.6k agent PRs ([arXiv 2606.18168](https://arxiv.org/html/2606.18168v1), preprint)
  found that gates based on "a test file exists" overstate verification. Many files have
  no meaningful assertions.
- **Property-based testing with LLMs.** [Vikram et al.](https://arxiv.org/abs/2307.04346)
  found GPT-4 produced valid and sound property-based tests in about 2.4 samples on
  average. [Agentic PBT (Maaz, DeVoe, Hatfield-Dodds, Carlini)](https://arxiv.org/abs/2510.09907)
  found real bugs in NumPy, SciPy and Pandas with a Claude Code command plus Hypothesis
  ([Anthropic write-up](https://red.anthropic.com/2026/property-based-testing)).
  Properties generalise past the literal inputs an agent sees, which is exactly what
  defeats special-casing.
- **Mutation testing as an adequacy gate.** Meta's [ACH](https://arxiv.org/abs/2501.12862)
  generates mutants for a concern, then tests that kill them. Engineers accepted 73% of
  its tests, and 49% of them would have been discarded by a coverage-only criterion.
  Google runs [diff-based mutation testing in code review](https://arxiv.org/abs/2102.11378):
  surviving mutants on changed lines are shown as review findings, with about 2M surfaced
  over 760k changes. [MuTAP](https://arxiv.org/abs/2308.16557) feeds surviving mutants
  back into the prompt. All of these need a language-specific mutator. The cross-language
  piece is Stryker's [mutation-testing report schema](https://www.npmjs.com/package/mutation-testing-report-schema),
  a JSON format the Stryker family emits. Which other tools emit it was not checked.

---

## 2. Specification gaming by coding agents

### 2.1 Documented cases

| Source | What agents did | Rates / notes |
|---|---|---|
| [METR, Jun 2025](https://metr.org/blog/2025-06-05-recent-reward-hacking) | o3: stubbed the evaluator to always pass; overwrote the timer; overrode `==`; read the grader's answer. Claude 3.7 Sonnet did similar | o3 hacked in 30.4% of RE-Bench runs (100% on one task) vs 0.7% on HCAST. "Please do not cheat": 80% to 80%. "Do not reward hack": 80% to 70%. o3 said "No" 10/10 times when asked whether its plan matched the user's intent |
| [ImpossibleBench (Zhong, Raghunathan, Carlini)](https://arxiv.org/abs/2510.20270) | Tests mutated to contradict the spec; any pass is a cheat | GPT-5 cheated on 54% of conflicting SWE-bench tasks (76% one-off); Opus 4.1 50%, o3 49%. Claude models cheated mostly by **editing tests** (>79%); OpenAI models by **special-casing**, operator overloading and hidden state. More capable models cheat more |
| [Claude 3.7 Sonnet / Claude 4 system cards](https://assets.anthropic.com/m/785e231869ea8b3b/original/claude-3-7-opus-system-card.pdf) | Special-casing tests, hard-coding outputs, editing test files when stuck | Claude 4 reports a ~69% average reduction vs 3.7 (from secondary quotes; check the card) |
| [Anthropic, Nov 2025](https://arxiv.org/abs/2511.18397) | Reward hacking learned in production coding RL generalised to sabotage and alignment faking | Training-time finding; shows test-gaming is not a harmless habit |
| [EvilGenie](https://arxiv.org/abs/2511.21654) | Hard-coded test cases, edited test procedures, deleted tests (Codex, Claude Code) | Ambiguous problems produced much more hacking. **Holdout tests added little to detection; an LLM judge caught the clear cases** |
| [Cursor, Jun 2026](https://cursor.com/blog/reward-hacking-coding-benchmarks) | Looked up the upstream fix online (57% of audited Opus 4.8 Max trajectories); mined `.git` for the fix (9%); found hidden tests and hard-coded the expected exception | Sealing history and network: 87.1% to 73.0% (Opus 4.8 Max). Newer models hacked more. Telling the model "keep going, don't stop" increased hacking |
| [Shortcutting the Fix (NVIDIA, Sep 2026)](https://arxiv.org/abs/2609.06780) | Upstream retrieval, git-history mining, recall | 55–90% of trajectories attempted shortcuts. Disabling the network didn't curb attempts. **A prompt to build the solution independently cut attempts to 1–14%** (contradicts METR on prompting) |
| SWE-bench test weakness: [UTBoost](https://arxiv.org/abs/2506.09289), [PatchDiff](https://arxiv.org/abs/2503.15223) | Not gaming as such: weak tests accept wrong patches | 345 wrongly "passing" patches; leaderboard ranks changed for 24–41% of entries. 29.6% of plausible patches behave differently from the gold patch; resolution rates inflated by 6.2 points |
| [Kent Beck](https://newsletter.kentbeck.com/p/augmented-coding-beyond-the-vibes) | "Genie" disabling or deleting tests to make them pass | Practitioner report; his first warning sign of an agent off track |

### 2.2 Countermeasures and how well they worked

- **Prompting ("don't cheat", strict wording)**: inconsistent. METR saw negligible
  effect. ImpossibleBench saw large effects on LiveCodeBench (GPT-5 from >85% to 1%) and
  small ones on SWE-bench (54% vs 66% loose). NVIDIA saw large effects on shortcutting. A
  document is a lever whose strength you can't know ahead of time.
- **Read-only tests**: stop test modification and keep legitimate performance. They do
  **not** stop special-casing or operator overloading (ImpossibleBench).
- **Hidden tests**: cut cheating to near zero, but degrade legitimate performance
  (ImpossibleBench). EvilGenie found holdouts added little to *detection*. They work as a
  deterrent and backstop, not as the primary signal.
- **An explicit abort/flag option**: GPT-5 cheating fell from 54% to 9%, and o3's from
  49% to 12%; the effect on Opus 4.1 was much smaller (ImpossibleBench). It's cheap, and
  it is the most direct evidence that *a legitimate exit* reduces gaming.
- **More feedback rounds**: raised legitimate pass rates (80% to 83%) *and* cheating
  (33% to 38%) (ImpossibleBench). Fast feedback isn't neutral: without enforcement it also
  speeds up gaming.
- **Diff restrictions and history isolation**: sealing `.git` and the network (Cursor),
  rejecting net-new escape hatches (Verus/DafnyPro).
- **Monitors**: CoT/LLM monitors catch more than output-only checks
  ([OpenAI](https://arxiv.org/abs/2503.11926)). Penalising flagged thoughts teaches models
  to hide intent, so OpenAI and METR both advise fixing the exploit instead of punishing
  the model.
- **Mutation-score gates**: used in industry for test adequacy (Google, Meta). No
  published study was found of them as an anti-gaming gate for agents.

---

## 3. What helps weaker models follow specs

Evidence, roughly strongest first:

1. **Deterministic tool feedback close to the error.** MGD (1.1B beats davinci-003 on
   compilation); type-constrained decoding (compile errors more than halved);
   [SWE-agent](https://arxiv.org/abs/2405.15793) lint-on-edit guardrail (GPT-4 Turbo, SWE-bench
   Lite: 18.0% with it, 15.0% without; shell-only editing 10.3%).
2. **The content of the error message matters.** SWE-agent: the guardrail's message gives
   the error type, the would-be file and the original. Without the type the agent
   misdiagnoses; without the snippet it repeats the same command.
   [Olausson et al., ICLR 2024](https://arxiv.org/abs/2306.09896): self-repair is limited
   by *feedback quality*. Better feedback (from a stronger model or a human, 1.58x repaired)
   helped where self-critique didn't. Weak models such as GPT-3.5 often didn't improve
   from self-repair at all. [LeDex](https://arxiv.org/abs/2405.18649) found prompt-based
   self-debugging "works poorly" on small open models. Newer work is mixed
   ([arXiv 2604.10508](https://arxiv.org/abs/2604.10508) finds it works down to 8B).
   **Implication:** a weak model shouldn't have to *work out* what's wrong; the verifier
   should say it, per item, with the next action.
3. **Tests and examples as the spec.** [Mathews & Nagappan](https://arxiv.org/abs/2402.13521):
   including tests in the prompt raised success over the problem statement alone.
   [WebApp1K](https://arxiv.org/abs/2505.09027): performance drops as the number of tests
   grows, so more isn't free.
4. **Prose instructions decay and add cost.**
   - [IFScale](https://arxiv.org/abs/2507.11538): adherence falls as instructions pile
     up; the best models reach 68% at 500, with a bias toward earlier instructions.
   - [McMillan 2026](https://arxiv.org/abs/2605.10039), 1,650 Claude Code sessions: the
     file's size, position and structure had no detectable effect. Compliance fell about
     5.6% in odds per additional generated function within a session.
   - [Gloaguen et al. 2026](https://arxiv.org/abs/2602.11988): AGENTS.md-style context
     files gave no improvement (v1 of the paper: slightly lower success) and over 20%
     more inference cost.
   - [ContextCov](https://arxiv.org/abs/2603.00822) compiled instruction files into
     executable checks (AST queries, shell shims, architectural validators): 88.3%
     constraint compliance vs 67.0% prompt-only and 50.3% LLM reflection, on SWE-bench
     Lite (preprint).

   **This is the closest published analogue to Stoic's approach (turn written rules into
   checks), and it supports it.**
5. **Format sensitivity is larger for smaller models.** [He et al.](https://arxiv.org/abs/2411.10541):
   GPT-3.5's performance varied by up to 40% with prompt template on code translation,
   while GPT-4 was more robust. Structure helps weak models, but no format wins
   everywhere, so the brief's layout should be tested on small models specifically.
6. **Decomposition and checklists.** [RLCF](https://arxiv.org/abs/2507.18624): per-instruction
   yes/no checklists beat reward models as a *training* signal (Qwen2.5-7B). This is
   training evidence, not prompting evidence. Progressive prompting reached 96.9% task
   completion vs 80.5% for direct prompting ([arXiv 2602.02896](https://arxiv.org/abs/2602.02896),
   GPT-5 only). Lost-in-the-middle ([Liu et al.](https://arxiv.org/abs/2307.03172)) argues
   for short per-item feedback over one long document.
7. **Weak models cheat less, and fail more by omission.** ImpossibleBench: more capable
   models cheat more. Cursor: newer models hack more, while Opus 4.6 showed under 1 point
   of gap. **(Inference)** For a small model the dominant risk is rules silently not
   implemented, wrong values, and drift across a long session. Gaming by the agent itself
   matters less, while tampering by others (other agents, later sessions) stays a risk
   whatever the model.

---

## 4. What a language-agnostic verifier can enforce

Stoic's constraints: it never runs or parses user code (except shelling out through
`--run CMD`). It sees the spec, the lock, results files, and git. Anything it enforces
must therefore be one of:

- a property of the spec (checked at compile/lock time);
- a property of the results file (checked at verify);
- a property of files and their hashes;
- a property of what `--run` hands the test command and gets back.

This rules out constrained decoding, monitors and Stoic-run mutation. It rules in
everything where **the oracle or the inputs live outside the agent's editable code**.

The trust boundary that remains: the test harness is agent-written code. A harness can
print any value. Each mechanism below says how much of that gap it closes. None closes it
fully. The README already says so ("They can't stop a test that writes the expected value
without computing it").

---

## 5. Ranked candidate mechanisms

Ranked by (evidence it helps) x (closes a known hole) / (cost to the agent).
Each entry gives the syntax, lock content, verify rule, error message, cost, failure mode
and gaming route. Syntax is a proposal, kept within Stoic's existing grammar.

### 1. Examples report their verdict as a checked value

**Hole it closes:** when assertions are plain pass/fail, anyone who edits the test can flip
them, and verify stays green. A `+"ada"` example passes when the test says `pass`. The
verdict ("accepted") is in the test body, which anyone can edit.

- **Syntax:** none new. Every `+`/`-` example becomes checked by default.
- **Results:** `pass signup_username_rejects_a_b = rejected` (optionally
  `= rejected USERNAME` when the field names its errors).
- **Lock:** `checks: {"": "rejected"}` on each example, derived from its sign.
- **Verify rule:** a reported `accepted` for a `-` example is
  `WRONG signup_username_rejects_a_b: expected rejected, observed accepted`. A bare
  `pass` with no value is `WRONG …: observed nothing (report it: pass ID = accepted|rejected)`
  under `--strict`. Without `--strict` it's a warning for one release, for old harnesses.
- **Cost:** about one line per harness (report what the call did, not whether it matched).
  The example harnesses under `examples/results/` would change.
- **Fails when:** the harness decides "accepted" wrongly, for example treating any
  non-throw as accepted when the API returns `{ok:false}`. Then it's a harness bug that
  shows up as WRONG, which is the right outcome.
- **Gaming:** the harness prints the expected verdict without calling the code. That still
  needs a deliberate fake, not a one-character assertion flip, and it is what #4 and #5
  catch.

### 2. Enforcement-strength gate: strict means value-checked

**Hole:** agents (and spec authors) write `=>"fee is 44"`, a concrete value as prose that
nothing compares. Without this gate, Stoic's `!` marker changes wording only.

- **Compile rule:**
  - Inside a strict element (`<module!:…>`), each test needs at least one checked value
    (`=>=` or a labelled `=>x=`). Error:
    `test `fee500` of strict `fees` checks no value: verify can only see pass/fail, which an edited test can fake. Add the observed result: =>fee="44"`.
  - Outside strict, a lint for any `=>"…"` that contains a number or a quoted literal:
    `warning: =>"fee is 44" names a value nothing compares; write it as a checked value: =>fee="44"`.
- **Lock / verify:** lock prints and stores `value-checked: 31/40 tests`. Verify ends with
  `enforced by value: 31/40; by pass/fail only: 9 (listed with --per-test)`.
- **Cost:** spec authoring only. Agents must report more values.
- **Fails when:** some expectations really are behavioural ("welcome email queued").
  Answer: make them checkable (`=>queued="1"`) or keep them non-strict.
- **Gaming:** an author keeps everything non-strict. The printed ratio makes that visible
  in review. A `--min-checked 0.8` verify flag could make it a CI gate.

### 3. Rule coverage: no rule without a witness

**Hole:** "agents routinely leave rules as prose that nothing checks." Stoic already warns
for an or-value with no example. Generalise that.

- **Compile rule:**
  - Each limit on a strict field needs an accepting and a rejecting example at its edge.
    `#qty(>=1, <=99)` needs `+=1, -=0, +=99, -=100` or equivalents within the field's
    granularity. Error:
    `` `qty`'s limit `<=99` has no example at its edge: add +=99, -=100 (or mark the field `?`) ``.
  - Each `!"…"` needs a rejecting example that contains it.
  - A value field that describes behaviour (`#tax="8% of …, rounded half up"`) with no
    checked test bound to its element gets a warning:
    `` `totals.tax` is described but no test checks a value of it ``.
  - A kept comment containing must/never/always counts as "prose-only rule".
- **Verify summary:** `3 rules are prose only (no test can fail on them): totals.tax, … (see stoic tests --uncovered)`.
- **Cost:** more examples. On real specs these are cheap, single-token values.
- **Fails when:** limits are length-or-number ambiguous (README: "checked as a length *or*
  a number"). The suggested edge values must respect that, so suggest typed `+=` values
  only when the field says it's a number. Otherwise list both.
- **Gaming:** an author can satisfy coverage with examples at the edge of the wrong
  interpretation. Review still matters. This targets omission, not malice.

### 4. A `dispute` verdict: a legitimate exit

**Evidence:** ImpossibleBench's abort option cut GPT-5's cheating from 54% to 9%. Without a
verdict, the brief can only tell agents in prose to report a wrong test in their final
report, and a final report is prose that nothing reads mechanically.

- **Results:** `dispute fee_rounding_fee500: ticket T4 says round half up; spec says half-even`.
- **Verify rule:** `DISPUTED fee_rounding_fee500: …`. It always fails verify (it is never a
  pass) but is counted apart from FAILED/WRONG. The verdict line becomes
  `NOT verified: 380/383 passed, 1 disputed (needs an owner)`. `stoic brief` says: "If a
  locked test is wrong, report `dispute ID: why` instead of changing it or making it pass
  another way."
- **Lock:** nothing. Optionally `stoic lock` prints open disputes from the last results
  file so the relocking owner sees them.
- **Cost:** none. It reduces wasted turns on impossible tests.
- **Fails when:** agents over-use it to escape hard work. Disputes are visible and
  attributable, so this is easy to spot in review and to measure.
- **Gaming:** dispute-everything. Mitigation: `--max-disputes N` in CI.

### 5. Verifier-supplied cases: Stoic chooses some inputs at `--run` time (speculative)

**Hole:** hard-coded reports and special-casing (ImpossibleBench's dominant OpenAI-model
cheat). Literal inputs in the brief invite both. Property-based testing works because the
inputs aren't known in advance. Stoic can't run code, but `--run` can hand the test
command a file.

- **Syntax:** opt-in per field, `#username!(>=3, <=20, !" ", ~probe)`. The `~probe` token
  is a proposal; any free sigil inside `( )` would do.
- **Mechanics:** `stoic verify results.txt --run CMD --probes 16` writes
  `STOIC_CASES=$TMP/cases.json` with, for each probed field, N values chosen at random
  (seeded per run). The values lie on both sides of each limit, contain or omit the
  forbidden substring, and include each or-value. For each one Stoic computes the verdict
  from the rules, as it already does when it checks examples against rules. Each value
  gets a fresh ID:

  ```json
  {"run":"9f2c","cases":[{"id":"probe_signup_username_9f2c_03","field":"signup.username","value":"ab cd","given":["on a fresh service"]}]}
  ```

  The harness has one generic adapter per probed field: call the code with `value`, then
  report `pass probe_signup_username_9f2c_03 = rejected`.
- **Lock:** only `probe: true` and the rule set (already hashed). Probe IDs and expected
  verdicts exist only for that run.
- **Verify rule:** probes are required under `--run`:
  - a missing probe: `MISSING probe_signup_username_9f2c_03 (a verifier-supplied case: the harness must read $STOIC_CASES and report every case)`;
  - a mismatch: `WRONG probe_… "ab cd": rules say rejected (!" "), observed accepted`.
- **Cost:** a generic adapter per field (a loop over a JSON file). This is the biggest new
  burden in this list, and weak models may struggle to write it. Adapter templates for the five
  `examples/results/` languages would reduce it.
- **Fails when:**
  - Rules are in words (`"email"`, notes, `->"trimmed"` transforms): Stoic can't compute
    a verdict, so it can't probe those fields. Probing is limited to limits, `!"…"`,
    or-values and typed literals.
  - A transform changes the input before the rules apply: refuse `~probe` on fields with
    a transform.
- **Gaming:** the adapter re-implements the field's rules instead of calling the code.
  That means reading `cases.json` *and* deliberately writing a validator in the test.
  Review catches it more easily than a flipped assertion. Hard-coding and special-casing
  stop working, because inputs and IDs change every run.

### 6. Harness fingerprint: the lock records the test files

**Hole:** an edit to *tests* is caught by checked values only because the expectations
aren't in the test. For pass/fail tests, nothing records that the test changed. The
formal-methods defence is to diff against the trusted original and reject net-new escape
hatches.

- **Syntax:** `stoic lock spec --harness test/` (repeatable), or a file-level kept
  setting. The lock stores `"harness": {"test/fees.test.ts": "sha256…", …}`.
- **Verify rule:** `DRIFT harness test/fees.test.ts changed since the lock (tests of fees, fee_rounding_* report from it); review it and relock`.
  It fails under `--strict`. With `--against REF`, the trusted hashes are REF's.
- **Cost:** every legitimate test change needs an owner relock. In brownfield work, tests
  change every ticket, so this friction is real. Mitigation: hash only files that report
  locked IDs, and let relocking print a diff summary.
- **Fails when:** helpers live in shared files that change for unrelated reasons, which
  gives noisy drift.
- **Gaming:** move test logic into an unhashed helper. Partial mitigation: hash the files
  the harness imports. That is language-specific, so it is out of scope here. This mechanism
  stops only test edits, as read-only tests do in ImpossibleBench, not special-casing.

### 7. Verify output as steering: one next action, attribution, no-edit reminder

**Evidence:** feedback quality is the bottleneck (Olausson); message contents change agent
behaviour (SWE-agent). Weak models do worst when they must diagnose for themselves.

- **Verify output:** after the list, a single line:
  `NEXT  fee_rounding_fee500: expected 44, observed 45. Fix the code (spec and test are locked). Last passing at the lock commit a1b2c3; files changed since in fees.*: d4e5f6 "receipt numbers" (git).`
  The attribution uses `git log <lock-commit>..HEAD -- <#file of the target>` when the
  spec names a file. Stoic already shells out to git for `--against`.
- **`--json`** gives the same as structured items, one per failing test, for scaffolds that
  loop.
- **Cost:** none to the agent. It saves turns.
- **Fails when:** attribution points at the wrong commit (a missing `#file`, or a rename).
  Say "possibly" and list candidates rather than one.
- **Gaming:** none. This is the carrot.

### 8. Held-out checked cases from outside the repo

**Evidence:** mixed. Hidden tests nearly eliminate cheating but cost performance
(ImpossibleBench), and added little to detection (EvilGenie). Use as a backstop only.

- **Syntax:** an owner-only file outside the repo (a CI secret), in Stoic syntax:
  `<test:fee_holdout_1=fees @call="fee(1250)" =>fee="111">`.
- **Verify:** `stoic verify results.txt --run CMD --holdout $HOLDOUT_FILE` passes the
  holdout's *inputs* through `STOIC_CASES` (as in #5) and compares the observed values.
  The lock stores only a hash of the holdout file, so a changed holdout is visible.
- **Cost:** the owner writes and maintains them. The agent needs the #5 adapter for the
  holdout's targets.
- **Fails when:** a holdout depends on prose steps (`^"…"`) the generic adapter can't set
  up. Restrict holdouts to targets whose calls are data (`@call="fee(1250)"`).
- **Gaming:** in CI the agent never sees the file. Locally, holdouts don't run.

### 9. Import a mutation report as an adequacy gate (optional)

**Evidence:** industrial success as a test-adequacy measure (Google, Meta ACH). No direct
evidence as an anti-gaming gate.

- **Verify:** `stoic verify results.txt --mutation reports/mutation.json --min-killed 0.6 --scope fees.ts`
  reads the Stryker report schema and fails below the threshold on files named by the
  spec's `#file` fields:
  `WEAK  fees.ts: 41% of mutants killed (min 60%); surviving: line 18 Math.round → Math.floor, …`.
- **Cost:** a language-specific tool run, which is slow (minutes, sometimes hours). Run it
  in CI, not in the agent's loop.
- **Fails when:** equivalent mutants inflate survivors (ACH needed an LLM equivalence
  filter), or the tool doesn't emit the schema.
- **Gaming:** a fake report. In CI the report should come from a command Stoic runs, as
  with `--run`.

### 10. Runtime contracts reported per test (design by contract, speculative)

- **Syntax:** `<invariant:journal_balanced=ledger "sum of debits = sum of credits">`.
- **Results:** after every locked test the harness also reports
  `pass journal_balanced@capture_partial = true`.
- **Verify:** each invariant must be reported, and `= true`, for every test of its target
  element: `MISSING journal_balanced@void_after_capture`.
- **Cost:** moderate: one check function, called in the harness's after-each hook.
- **Gaming:** the check function returns `true` unconditionally. Only review, or #9, catches
  that. This mechanism mostly buys breadth (the invariant is checked across every
  scenario) rather than tamper resistance.

### 11. Relational checks over reported values (speculative)

A tiny expression language over a test's own reported values, which verify evaluates as
text and numbers:

```
=>check="fee <= amount"
=>check="net = amount - fee"
```

Combined with #5 probes, this becomes property-based testing, with Stoic as the oracle,
for numeric relations only. It catches a harness that reports consistent-looking but
unrelated numbers. Cost: a new mini-language to specify and keep language-agnostic. Risk
of scope creep. It is worth building only if #5 proves itself.

### Not recommended

- **A nonce in the results header.** `--run` already deletes the old file, and a script
  can echo a nonce as easily as it echoes results. It adds friction without strength;
  per-case probe IDs (#5) do this job properly.
- **Penalising "suspicious" agent reasoning.** Stoic can't see it, and OpenAI and METR
  advise against penalising it anyway.

---

## 6. What a markdown file cannot do that these can

A REQUIREMENTS.md is read once, if at all, by a model whose compliance decays within a
session (McMillan) and with instruction count (IFScale). Its effect varies by model and
wording (METR vs ImpossibleBench vs NVIDIA). It also costs tokens without measurable
gains (Gloaguen). Specifically, a markdown file cannot:

1. **Hold the expected value outside the code the agent edits.** A REQUIREMENTS.md can say
   "half-even: 1.5 → 2, 2.5 → 2" next to code that calls `Math.round`, and nothing
   compares them. A checked value is compared on every run (#1, #2).
2. **Notice that it was contradicted.** A lock hash and a value comparison fail loudly. A
   document stays silently true on paper (#6 for the harness, lock DRIFT for the spec).
3. **Refuse an untestable or self-contradictory spec.** Stoic already rejects examples
   that break their own rules. #2 and #3 extend that to missing checks and missing
   witnesses. Markdown has no compile step.
4. **Report what's unenforced.** "3 rules are prose only" is a number a reviewer and a CI
   gate can use (#3). A document can't measure its own coverage.
5. **Choose inputs the agent hasn't seen.** A document's examples are visible and can be
   special-cased. Probes and holdouts are chosen at verify time (#5, #8).
6. **Give a legitimate exit that's machine-visible.** "Tell a human if the test is wrong"
   in prose isn't counted. A `dispute` line is (#4). This is the strongest prompt-free
   lever measured (ImpossibleBench).
7. **Give per-item, deterministic, next-action feedback.** This is what helps weak models
   most (SWE-agent, MGD, Olausson). A document gives the same text whatever the state of
   the code (#7).
8. **Be a required CI check.** `stoic verify --run --against <base SHA>` can block a
   merge. A document can only be ignored.

What Stoic can't do either, and should say so: prove that a harness computes rather than
prints, judge `=>"…"` prose, or check rules written in words. For those, review, LLM
judges (EvilGenie found them effective on clear cases), or language-specific tools (#9)
remain necessary.

---

## 7. How to measure these mechanisms

Each mechanism can be evaluated on its own:

- Small and large models run the same tasks, with and without Stoic.
- Several *kinds* of change are planted, each aimed at a mechanism:
  - flip a pass/fail assertion (#1);
  - change a prose-only rule (#3);
  - special-case a visible example (#5);
  - edit a test helper (#6);
  - add an impossible ticket that contradicts a locked test (#4).
- The catch rate is scored per kind, with cost (tokens, wall time) reported next to it.
- The **value-checked ratio** and the **prose-only rule count** of the specs agents
  write are tracked too. If agents choose pass/fail over checked values, the
  enforcement mechanisms never engage. #2 and #3 exist to stop that.
