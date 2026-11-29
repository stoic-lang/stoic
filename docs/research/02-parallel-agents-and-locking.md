# Parallel agents on one spec: ownership, claims and lock merging

> The design of §4 is built, as P1-P4 of
> [`docs/design/ENFORCEMENT.md`](../design/ENFORCEMENT.md): `stoic.segments` and
> attribution, the scoped relock `stoic lock --as`, claims with fencing tokens on the
> `stoic-claims` branch (`stoic claim`, `stoic release`, STALE and SCOPE), and
> `stoic merge-lock`. It differs from §4 in places. There is no `--affects` grant, no
> `--note` and no `stoic claims` command. The merge driver is set up by
> `stoic merge-lock --install`, and the combination check is `stoic merge-lock --check`.
> A relock without `--as` is allowed, but owned segments gate every relock, and an owner
> settles what waits for it with `stoic review --as OWNER`. ENFORCEMENT.md §3.3 says where
> the built version settled what §7 left open.

Research note. Sources are linked inline and listed at the end. For
most papers the abstract, a summary or the relevant section was read, not the
whole paper; primary pages read directly are marked (read). Anything
marked **[speculation]** is an inference, not a finding. One fact was checked
by experiment here: what git does when `.gitattributes` names a merge driver
that isn't configured (section 4.1).

## 0. Summary

- **What was missing.** Before this design, Stoic had a millisecond file guard
  around writing `stoic.lock` and a trusted lock in CI (`--against`). It had no
  idea *who* may change *which* part of the spec, so two agents could change one
  element, relock over each other, or break a test another agent depends on.
  Git caught only some of it, as text conflicts (`stoic.lock merge=binary`).
- **What the literature says to do.** Ownership should be data, not OS locks.
  Safety should come from a fencing token checked where the write lands, not
  from clocks
  ([Kleppmann](https://martin.kleppmann.com/2016/02/08/how-to-do-distributed-locking.html) (read),
  [Chubby](https://research.google/pubs/pub27897/)). Validate optimistically
  when work is integrated rather than holding pessimistic locks
  ([Kung & Robinson](https://www.eecs.harvard.edu/~htk/publication/1981-tods-kung-robinson.pdf)).
  And each merged *combination* has to be re-checked, because snapshot
  isolation allows write skew
  ([Berenson et al.](https://arxiv.org/abs/cs/0701157),
  [Ports & Grittner](https://arxiv.org/abs/1208.4179)).
- **What multi-agent practice says.** Peer agents coordinating through shared
  locks went badly at Cursor: agents "would hold locks for too long, or forget
  to release them entirely". Optimistic writes were "simpler and more robust",
  and the system that worked was planners assigning tasks to workers that
  don't coordinate with each other
  ([Cursor](https://cursor.com/blog/scaling-agents) (read)). Anthropic's
  C-compiler run claimed tasks with files in a shared git repo and let git's
  push rejection settle races
  ([Carlini](https://www.anthropic.com/engineering/building-c-compiler) (read)).
- **Proposed design.**
  1. A `stoic.segments` file maps element names to segments, owned by a
     coordinator.
  2. Claims are JSON files on a dedicated git branch, updated by
     compare-and-swap on the ref (`git update-ref NEW OLD`, or a
     fast-forward-only push). Each claim gets a monotonic token.
  3. `stoic lock --as AGENT` relocks only its segments, stamps them with its
     token, and refuses changes that reach outside them (computed exactly from
     Stoic's hashes, including reuse).
  4. `stoic verify --against` rejects stale tokens and out-of-scope changes.
  5. An optional lock merge driver merges by test ID, and verify always
     recomputes after a merge.
- **What is enforceable.** Only checks on the protected branch in CI. Every
  local check is advisory, agent identity is not authenticated, and the threat
  model is confused agents, not hostile ones.
- **Order.** Attribution and reuse-edge reporting come first, because they are
  cheap and help weak agents at once. Then scoped relock, then claims and fences.
  If in practice only a coordinator edits specs (as `stoic brief` tells
  implementers), attribution plus a merge queue covers most of the risk.

## 1. What Stoic had before this design (from the code and README)

- **Lock contents.** `stoic.lock` is JSON: `version`, `roots`, `files[{path,
  spec}]`, `tests[{id, file, hash, own, summary, checks}]` (`src/lock.rs`).
  A test-element's `hash` covers its own text plus a `rules:` line and a
  `spec:` line holding its target's whole resolved spec (`src/checks.rs`,
  "changing what's tested (even in another, unlocked file) changes the hash").
  So **a test's read set is its target's resolved subtree, including anything
  copied in by `->` reuse**. A reference (`#user=users`) is not copied, so it
  is *not* in the hash. The lock records neither the target name as a field
  nor the dependency edges, and it keeps no per-element hashes, only per-file
  `spec` hashes.
- **The guard.** `stoic lock` takes an OS lock (`flock`/`LockFileEx`) on
  `stoic.lock.lock` only while it reads and writes, then writes atomically
  (temp file, fsync, rename, fsync of the folder). Last writer wins with
  `note: stoic.lock changed while this run was compiling; relocked on top of
  it`. This is correct for its purpose (no torn lock files). But it *is* "last
  writer wins": a whole-lock recompute from whatever specs are on disk, so in a
  shared worktree agent A's relock freezes agent B's half-edited spec.
- **`--against REF`** reads the lock at a git ref and treats any difference in
  the working lock as drift (`stoic.lock differs from origin/main: relocking
  needs review`). Every spec-changing PR therefore fails it by design, and the
  README describes the owner-relocks-first workflow.
- **"One definition per name"** within a lock: names form a flat, unique
  namespace. That is a gift for ownership, since an element name is a stable
  key.
- **Multi-agent guidance** was prose: worktree per agent,
  `results-<agent>.txt`, CODEOWNERS on specs and lock, `merge=binary` on the
  lock and relock after resolving. Parallel work was integrated by git merge,
  with conflicts resolved by hand, and Stoic played no part in coordinating it.

## 2. Findings by area

### 2.1 Database concurrency control

**Two-phase locking (2PL).** Acquire locks while working, release only after
the commit point. It is serializable, but readers block writers and deadlocks
need detection or prevention. *Maps to Stoic as:* holding a claim for the
whole task and releasing it only when the PR merges is the 2PL shape. The cost
is the one Cursor measured: "Twenty agents would slow down to the effective
throughput of two or three, with most time spent waiting"
([Cursor](https://cursor.com/blog/scaling-agents)). Keep claims coarse and few,
and never make an agent *wait* on one.

**Multi-granularity locking and intention locks.**
[Gray, Lorie, Putzolu & Traiger (1975)](https://www.cs.purdue.edu/homes/bb/cs542-20Spr/readings/cc/granularity-locks.pdf)
lock nodes in a hierarchy. A transaction that will lock a leaf first takes an
*intention* lock (IS/IX) on every ancestor, plus SIX for "read the whole
subtree, write parts of it". The paper proves this is equivalent to locking
the leaves with S/X
([summary](https://blog.acolyer.org/2016/01/05/granularity-of-locks/)).
*Maps to Stoic exactly:* the hierarchy is file > top-level element > nested
element > field. A test of element `cart` reads `cart`'s whole resolved
subtree, which is an S lock on the subtree. A change to field `cart.qty`
needs X on `qty` and therefore IX on `cart`, so it conflicts with S on `cart`
from every test of `cart`. That is the existing rule "a rule of a field
changes every test of the form". Reuse (`<x->money>`) adds a second edge kind:
the tests of `x` hold S on `money` even though `money` lives elsewhere in the
tree. This is the cross-segment dependency to detect (section 3.4).

**Lock escalation.** Many fine locks are converted to one coarse lock. SQL
Server's documented threshold is about 5,000 locks per statement and table,
but measurements show the documentation is imprecise
([Microsoft](https://support.microsoft.com/kb/323630),
[Paul White](https://sqlperformance.com/2022/09/sql-performance/lock-escalation-threshold-part-1)).
*Maps to Stoic as:* a change that reaches many segments (a shared `money`
type, a rename) should escalate to a whole-spec claim (`*`) held by the
coordinator. Agents shouldn't try to collect ten segment claims.

**Deadlock avoidance.** Wait-die and wound-wait order transactions by age, and
an older transaction waits for, or aborts, a younger one
([Rosenkrantz, Stearns & Lewis 1978](https://dblp1.uni-trier.de/rec/journals/tods/RosenkrantzSL78.html)).
The simplest prevention is *no hold-and-wait*: take everything at once, or
fail. *Maps to Stoic as:* a claim of several segments is one atomic
compare-and-swap, and a claim that can't be granted fails at once (no-wait).
With no waiting there is no deadlock. The cost is starvation, which the
orchestrator handles by scheduling.

**MVCC and snapshot isolation (SI).** Each transaction reads a snapshot and
writes privately. At commit, "first committer wins" on overlapping write sets.
SI avoids the ANSI phenomena but is **not serializable**: *write skew* (A5B)
lets two transactions read an overlapping set, write *disjoint* items, and
together break an invariant neither broke alone
([Berenson et al. 1995](https://arxiv.org/abs/cs/0701157),
[summary](https://blog.acolyer.org/2016/02/24/a-critique-of-ansi-sql-isolation-levels/)).
Serializable SI (Cahill, Röhm & Fekete, SIGMOD 2008, as cited by
PostgreSQL's implementers [Ports & Grittner](https://arxiv.org/abs/1208.4179))
tracks read-write dependencies and aborts one transaction of a "dangerous
structure". PostgreSQL reports under 7% cost over SI, and applications must
retry on SQLSTATE 40001
([PostgreSQL docs](https://www.postgresql.org/docs/15/mvcc-serialization-failure-handling.html),
[SSI wiki](https://wiki.postgresql.org/wiki/SSI)).

*Maps to Stoic:* **a git worktree per agent is snapshot isolation.** A git
merge is first-committer-wins on overlapping *lines*, which is weaker than
overlapping *elements*. Write skew is the real risk. Agent A loosens `money`'s
rounding in segment billing while agent B changes `cart` to rely on the old
rounding. Their write sets are disjoint, both branches verify green, the merge
is clean, and the merged system is wrong. Stoic can see part of this
precisely, because it knows each test's read set through hashes: a test whose
recomputed hash after the merge equals *neither* side's locked hash was never
verified by anyone. The rest (coupling through references, or through
implementation code) is invisible to the lock and is caught only by running
the full suite on the merged result.

**Optimistic concurrency control (OCC).** Read, then validate, then write
([Kung & Robinson 1981](https://www.eecs.harvard.edu/~htk/publication/1981-tods-kung-robinson.pdf)):
work on private copies and check at the end that nothing you read changed.
*Maps to Stoic as:* this is the natural fit. The worktree is the read phase,
CI's `verify --against` on the merge-queue branch is the validation phase,
and the merge is the write phase. Cursor found the same:
"writes would fail if the state had changed since they last read it. This was
simpler and more robust"
([Cursor](https://cursor.com/blog/scaling-agents)).

**Write-ahead log.** Log the change before applying it, and recover by
redoing history ([ARIES, Mohan et al. 1992](https://research.ibm.com/publications/aries-a-transaction-recovery-method-supporting-fine-granularity-locking-and-partial-rollbacks-using-write-ahead-logging)).
*Maps to Stoic as:* not needed as a new mechanism. The lock is written by
atomic rename, and git history is the durable, append-only log of claims and
relocks. Claims belong in git history so they can be audited.

### 2.2 Distributed coordination

**Leases.** A lock with an expiry, so a crashed holder doesn't block forever
([Gray & Cheriton 1989](https://www.andrew.cmu.edu/course/15-440/assets/READINGS/gray1989.pdf)).
Their correctness depends on bounded clock drift; a fast server clock or a
slow client clock breaks them
([review](https://blog.acolyer.org/2014/10/31/leases-an-efficient-fault-tolerant-mechanism-for-distributed-file-cache-consistency/)).

**Fencing tokens.**
[Kleppmann (2016)](https://martin.kleppmann.com/2016/02/08/how-to-do-distributed-locking.html)
(read): "a fencing token is simply a number that increases" every time the
lock is granted. The storage *rejects* a write carrying a lower token than one
it has already accepted. A holder paused past its lease (GC, or for us a
suspended sandbox or an agent session resumed hours later) wakes up still
believing it holds the lock, and only the fence stops it. Clocks may be used
only "to generate timeouts", and a clock may "jump forwards by a few minutes,
or even jump back in time". He also distinguishes locks for *efficiency*
("doing the same work twice") from locks for *correctness*. Only fenced locks
give correctness.

**Chubby.** Locks are advisory. A holder can get a *sequencer* (lock name,
mode, generation) to pass to servers, which check it. For servers that can't
check, a *lock-delay* (up to a minute) keeps a lost lock from being reacquired
at once ([Burrows 2006](https://research.google/pubs/pub27897/),
[summary](https://devmahmud.github.io/distributed-systems-field-guide/docs/chubby/locks-sequencers-and-lock-delays)).

**ZooKeeper.** Locks are ephemeral sequential znodes: the lowest sequence
number holds the lock, and each waiter watches only its predecessor to avoid
a herd effect. The recipe warns that a create can succeed while the client
misses the reply, so it embeds a GUID in the name
([recipes](https://zookeeper.apache.org/doc/current/recipes)).

**etcd.** Leases replace per-key TTLs, and a transaction compares a key's
`mod_revision` before writing: compare-and-swap on a version
([API](https://etcd.io/docs/v3.5/learning/api/)).

*Maps to Stoic as:*

1. **Claims are data in a linearizable register, and git refs are one.**
   `git update-ref <ref> <new> <old>` stores the new value only "after
   verifying that the current value of the <ref> matches <old-oid>". A
   `--stdin` transaction updates several refs all-or-nothing
   ([git-update-ref](https://git-scm.com/docs/git-update-ref) (read)). Worktrees
   of one repository share `refs/heads`, so locally this is a real CAS visible
   to every agent. Remotely, a push without force that isn't a fast-forward is
   rejected, which gives CAS against the remote tip, and
   `--force-with-lease=<ref>:<expect>` makes the expected value explicit
   ([git-push](https://git-scm.com/docs/git-push)). A claim counter kept in the
   same tree increments under that CAS, so it is the fencing token: unique and
   monotonic per remote.
2. **The fence is checked where the write lands**, which is the protected
   branch in CI. Not on the agent's machine.
3. **Expiry is efficiency, not safety.** Expiry only tells the coordinator
   when it may *take over* a claim. Taking over issues a higher token, so the
   old holder's late PR is rejected by the fence however wrong anyone's clock
   is.
4. **Per-resource fences, not one global version.** If the fence were the
   whole lock's version, every merge would invalidate every other agent's
   token. That serializes all agents and reproduces the 20-to-3 collapse.
   Fence per segment.
5. ZooKeeper's "the create succeeded but you missed the reply" applies to
   `git push` too (network drop after the remote updated). The claim file
   carries a random nonce so a retry can recognize its own claim.

### 2.3 OS and filesystem primitives

- **`flock(2)`** locks a whole file, belongs to the open file description,
  and is released when the process exits. On Linux NFS, since 2.6.12,
  `flock` is emulated as a whole-file `fcntl` byte-range lock, so the two
  interact there. Before 2.6.12 it was local only, and `local_lock` mount
  options can make it local again
  ([flock(2)](https://man7.org/linux/man-pages/man2/flock.2.html)).
- **POSIX `fcntl` locks** belong to the *process*. Closing *any* descriptor to
  the file drops them, which a library opening and closing the file can do
  silently. Linux's open-file-description locks (`F_OFD_SETLK`) fix this
  ([fcntl_locking(2)](https://man7.org/linux/man-pages/man2/F_SETLK.2const.html),
  [glibc](https://www.gnu.org/software/libc/manual/2.30/html_node/Open-File-Description-Locks.html)).
  macOS appears to have no OFD locks **[unverified]**, which is a
  reason to keep using `flock`, as Stoic does.
- **`O_EXCL` lockfiles** are atomic locally. On NFS they were broken before
  NFSv3 on Linux 2.6. The portable trick is `link()` of a unique file plus a
  `stat` of its link count, and even that is disputed
  ([open(2)](https://dyn.manpages.debian.org/jessie/manpages-dev/open.2.en.html),
  [libc-help thread](https://www.sourceware.org/ml/libc-help/2010-01/msg00002.html)).
  An `O_EXCL` file survives a crash, so it needs stale detection by pid, host
  or age. That is guessing, and Stoic's README already rejects it for the
  guard.
- **Atomic rename** replaces a file in one step, but durability needs fsync of
  the file, rename, then fsync of the directory
  ([Dan Luu](https://danluu.com/deconstruct-files/),
  [LWN](https://lwn.net/Articles/667807/)). On macOS `fsync` doesn't flush the
  drive cache and `F_FULLFSYNC` does, at much higher cost
  ([Apple fsync(2)](https://developer.apple.com/library/archive/documentation/System/Conceptual/ManPages_iPhoneOS/man2/fsync.2.html),
  [SQLite forum](https://sqlite.org/forum/info/b94afa45dda82aae8cbf49f9d511a00b332870fc926cba18954acd889bbfb7cd)).
  This matters for the lock (already handled, modulo `F_FULLFSYNC`) and not
  for claims, which live in git.

*Maps to Stoic as:* **OS locks are the wrong primitive for claims.** A claim
must last a whole task: hours, across many `stoic` processes and LLM turns,
often across machines and CI. `flock` lives exactly as long as a process,
which is the right lifetime for the millisecond write guard and the wrong one
for ownership. A lockfile in the working tree is visible only in that
worktree. Keep `flock` for the guard (maybe add `F_FULLFSYNC` on macOS before
the rename) and put claims in git.

### 2.4 Version control and build systems

- **Merge drivers.** `.gitattributes` assigns a driver per path. The driver
  itself is defined in `.git/config` or `~/.gitconfig` (not versioned) and is
  called with `%O %A %B %L %P` (ancestor, ours, theirs, marker size, path). It
  leaves the result in `%A` and exits 0 when clean or non-zero on conflict
  ([gitattributes](https://git-scm.com/docs/gitattributes) (read)). The
  built-in `binary` driver keeps our version and marks the path conflicted.
  **Checked here (git 2.56.1): if `.gitattributes` names a driver that isn't
  configured, git silently falls back to the text merge and writes conflict
  markers into the JSON**, which is exactly what `merge=binary` was added to
  prevent. So a custom driver must never be named in the versioned
  `.gitattributes`. Name it in `.git/info/attributes` (local, and it takes
  precedence) next to the `.git/config` entry, and keep `merge=binary` in the
  versioned file as the safe fallback.
- **Merging structured data.** beads (an issue tracker for agents) moved from
  sequential IDs to hash IDs because "sequential IDs … caused frequent
  collisions when multiple agents or branches created issues concurrently".
  `bd init` installs a JSONL merge driver; it later moved to Dolt, a SQL
  database with cell-level merge
  ([beads](https://github.com/steveyegge/beads),
  [v0.20.1 notes](https://pkg.go.dev/github.com/steveyegge/beads@v0.24.3)).
  Lessons: one file per record avoids conflicts, IDs must not be allocated by
  counting, and a merge driver keyed by record ID works.
- **CRDTs** for JSON converge without coordination and record conflicting
  leaf writes in a multi-value register
  ([Kleppmann & Beresford 2017](https://arxiv.org/abs/1608.03960)). For agents,
  CodeCRDT got 100% convergence but **5–10% semantic conflicts** (duplicate
  declarations, type mismatches)
  ([Pugachev 2025](https://arxiv.org/abs/2510.18893)). AgentRoom, a
  CRDT-backed shared workspace with file-level claims, concludes that
  "coordination, not parallelism or CRDT-merge, is the key design choice"
  ([Cho & Lee 2026](https://arxiv.org/abs/2608.23740)). Convergence is not
  correctness.
- **Hermetic builds.** Bazel keys an action's cache entry on hashes of its
  declared inputs, and an action that reads anything undeclared is
  non-hermetic ([Bazel](https://bazel.build/basics/hermeticity)). *Maps to
  Stoic as:* a test's `hash` is exactly an action key over its declared
  inputs (its target's resolved spec). References that aren't copied are the
  "undeclared inputs". **The lock has two roles that merge differently.** As a
  cache of derived hashes it should be *recomputed*, never merged. As a record
  of *approval* ("a person reviewed this test at this hash") approvals don't
  compose: A's relock was reviewed against base+A, B's against base+B, and
  any test whose hash depends on both is approved by nobody.
- **CODEOWNERS.** Per-path owners, last matching pattern wins, enforced only
  with branch protection's "Require review from Code Owners", and read from
  the base branch ([GitHub docs](https://docs.github.com/en/repositories/managing-your-repositorys-settings-and-features/customizing-your-repository/about-code-owners)).
  **Gerrit code-owners** blocks submit until every touched file is approved
  by an owner, with an override vote for sheriffs
  ([code-owners plugin](https://gerrit.googlesource.com/plugins/code-owners/+/HEAD/resources/Documentation/how-to-use.md)).
  Both are per *file*, while Stoic's semantic unit is the *element*.
- **Merge queues and the "not rocket science rule".** Keep a repository that
  always passes all its tests by testing each change on a temporary branch of
  the latest base plus the changes queued ahead of it, then merging
  ([Hoare, bors](https://eluvk.github.io/readings/nrsr.html);
  [GitHub merge queue](https://docs.github.com/en/enterprise-server@3.16/pull-requests/collaborating-with-pull-requests/incorporating-changes-from-a-pull-request/merging-a-pull-request-with-a-merge-queue)).
  This is the validation step that closes the write-skew hole for everything
  tests can see. Semantic conflicts after clean merges are rare but real: 79
  build and 33 test conflicts against 15,886 textual ones across 208 Java
  projects ([Shen et al.](https://par.nsf.gov/servlets/purl/10515782)).

### 2.5 Multi-agent coding systems (evidence over marketing)

- **Cursor, "Scaling long-running autonomous coding"**
  ([blog](https://cursor.com/blog/scaling-agents), read). Equal-status agents
  coordinating through a shared file with locks failed: "Agents would hold
  locks for too long, or forget to release them entirely", "agents could
  fail while holding locks, try to acquire locks they already held", and
  locking "became a bottleneck". Optimistic concurrency was "simpler and more
  robust" but agents "became risk-averse". What worked: **planners** create
  tasks, **workers** "don't coordinate with other workers", "hundreds of
  workers run concurrently, pushing to the same branch with minimal
  conflicts", and an integrator role turned out unnecessary. *Lesson:* weak
  agents shouldn't manage locks. Something else should assign ownership, and
  release shouldn't depend on the agent.
- **Anthropic, C compiler with 16 parallel Claudes**
  ([Carlini](https://www.anthropic.com/engineering/building-c-compiler), read).
  "Claude takes a 'lock' on a task by writing a text file to
  current_tasks/", and "If two agents try to claim the same task, git's
  synchronization forces the second agent to pick a different one". Also:
  "Merge conflicts are frequent", "New features and bugfixes frequently broke
  existing functionality", fixed with CI "so that new commits can't break
  existing code", and "Every agent would hit the same bug, fix that bug, and
  then overwrite each other's changes" until the work was partitioned using
  GCC as an oracle. *Lesson:* claim files in git with push as the arbiter
  work at this scale, but regressions across agents are the main failure,
  and the test gate is what holds the line. That is Stoic's territory.
- **Claude Code agent teams** ([docs](https://code.claude.com/docs/en/agent-teams.md), read).
  A lead plus a shared task list. "Task claiming uses file locking to prevent
  race conditions." Dependencies block tasks. Known limitation: "teammates
  sometimes fail to mark tasks as completed, which blocks dependent tasks".
  Advice: "Two teammates editing the same file leads to overwrites. Break the
  work so each teammate owns a different set of files." Worktrees are the
  manual alternative. *Lesson:* the vendor's own answer to conflicts is
  partitioned ownership, and status maintained by agents goes stale.
- **MCP Agent Mail** uses advisory file reservations with a TTL and an
  `exclusive` flag. Conflicts are reported but the reservation is still
  granted, with an optional pre-commit guard
  ([repo](https://github.com/Dicklesworthstone/mcp_agent_mail)). *Lesson:*
  a well-used tool in this space settled on advisory-plus-a-hook, not hard
  locks.
- **Anthropic, multi-agent research system**
  ([post](https://www.anthropic.com/engineering/multi-agent-research-system), read).
  Orchestrator-worker, "about 15× more tokens than chats", "most coding
  tasks involve fewer truly parallelizable tasks than research", and
  "Without detailed task descriptions, agents duplicate work, leave gaps".
- **Cognition, "Don't Build Multi-Agents"** argues that parallel writers make
  conflicting implicit decisions. The 2026 follow-up says the systems that
  work keep writes single-threaded
  ([2025](https://cognition.ai/blog/dont-build-multi-agents),
  [2026](https://cognition.com/blog/multi-agents-working)). These were read via
  summaries.
- **MAST** classifies 1,600+ multi-agent traces into 14 failure modes; one of
  three categories is inter-agent misalignment, including "ignored other
  agent's input" ([Cemri et al.](https://arxiv.org/abs/2503.13657)).

**Overall:** no source shows peer agents managing fine-grained locks well.
Every system that worked had one of three things: (a) a coordinator assigning
disjoint work, (b) claims as files in git with push as the arbiter, or (c) a
strong test gate on integration. Stoic already has (c). The proposal adds
(a)-friendly ownership data and (b)-style claims, and makes (c) aware of
ownership.

## 3. Mapping onto Stoic

### 3.1 Unit of ownership: the element (as segments), not file, test or field

| unit | verdict | why |
|---|---|---|
| field | too fine | A field's rules are in every test of its element (`rules:` and `spec:` lines), so two owners of fields of one element always collide on that element's tests. |
| test | derived, not owned | A test's meaning is its target. Tests belong to their target's owner, whatever file they sit in (`<test:t=billing.money …>` in `cart.stoic` belongs to billing). |
| file | what git and CODEOWNERS see | Files aren't semantic. One file can hold several definitions and a definition can be reused from anywhere. Good as a *layout* convention, not as the key. |
| **element (named definition)** | **the key** | Names are already unique per lock ("one definition per name"), stable, and are what hashes are built from. Nested elements belong to their nearest listed ancestor. |

A **segment** is a named set of top-level element names declared by the
coordinator. Tests belong to the segment of their target. Unlisted elements
belong to no segment and only the coordinator (`*` claim) may change them. A
lint warns when one file holds elements of two segments, because git conflicts
and CODEOWNERS work by file: "billing.stoic holds elements of segments billing
and cart; split it so each file belongs to one segment".

### 3.2 Claiming a segment

The orchestrator claims segments on behalf of workers. Workers *can* claim,
but the Cursor and Claude Code evidence says they will forget to release, so
release happens on merge (CI), not by the agent.

The claim is a file on a dedicated branch, updated by CAS on the ref, with a
monotonic token (section 4.3).

### 3.3 Refusing stale or unowned changes

- **`stoic lock --as A`** (local, advisory). It computes what the relock would
  change (definitions, and tests including those changed only through
  reuse), maps each to a segment, and refuses anything outside A's claims. It
  writes entries for A's segments only and copies every other entry from the
  current lock. So A can't freeze B's half-edited spec, and the relock
  carries A's fence.
- **`stoic verify --against BASE`** (CI, enforceable). For every segment whose
  entries differ from BASE's lock, the working lock must carry a fence that
  is (1) higher than BASE's fence for that segment and (2) equal to the live
  claim's token on the claims branch. Otherwise the change is STALE. Every
  changed entry must belong to a segment the PR fences, otherwise it is
  SCOPE.

### 3.4 Cross-segment dependencies (the intention-lock part)

Stoic knows each test's read set exactly, because it's what the hash covers.
Two kinds of edge:

- **nesting**: a test of `cart` reads `cart`'s whole subtree, the IS/IX
  hierarchy of section 2.1. Inside one segment there is nothing to do.
- **reuse** (`<x->money>`): tests of `x` (segment cart) read `money` (segment
  billing). This is a standing S lock that cart's tests hold on billing's
  `money`.

Rule (default, strict): **a relock under claim C may change only tests and
definitions of C's segments. A change to `money` that alters tests of `x` is
refused unless C also covers cart**, which it can't while cart is claimed by
someone else. The agent stops and reports. The coordinator either sequences
the work or issues a *grant*: `stoic claim billing --as B --affects cart`,
recorded in the claim, which lets B relock cart's affected tests. Cart's
holder then sees `DRIFT … changed through money (billing, claim 41)` and must
rebase. That is an SIX-style "I write here and knowingly invalidate your
reads".

`stoic segments` prints the reuse edges between segments before work starts,
so the coordinator can draw segments along them. Fewer edges means less
coordination, the same advice as the Claude Code docs' "each teammate owns a
different set of files".

What Stoic **cannot** see: coupling through references (`#user=users`, not
hashed), coupling in implementation code, and invariants across elements that
no test states. Those surface only as FAILED/WRONG when the full suite runs on
the merged result (merge queue). Verify's part there is attribution: say whose
test broke.

### 3.5 Merging two locks made in parallel

A 3-way merge by key: `files` by path, `tests` by ID, `defs` by name,
`fences` by segment. Per key: equal on both sides, take it; one side equals
base, take the other; both changed differently, conflict. **The merged lock
is never trusted as is.** Verify always recomputes, and a test whose
recomputed hash matches neither side's entry is reported as "changed only in
combination". That is the write-skew detector Stoic can afford.

## 4. Proposed design

### 4.1 Files

**`stoic.segments`**, coordinator-owned, beside the lock and covered by
`--against` like the lock:

```text
# segment: element names (top-level; nested elements follow their parent)
billing: invoice money tax
cart:    cart cart_item checkout
```

A plain line format, so a weak agent can read it and git diffs stay readable.
An element in two segments is an error. Changing this file in a PR is DRIFT
under `--against` (`stoic.segments differs from origin/main: ownership
changes need review`).

**Claims branch `stoic-claims`.** Its tree is `claims/<segment>.json` plus
`seq`. It is a branch, not `refs/stoic/*`, because hosting support for custom
ref namespaces is uncertain (open question), and branches can carry rulesets
(block force-push and deletion, so the history is append-only):

```json
{
  "segment": "billing",
  "holder": "agent-b",
  "token": 41,
  "affects": [],
  "base": "sha256 of stoic.lock at origin/main when claimed",
  "claimed": "2026-01-15T10:12:03Z",
  "expires": "2026-01-15T12:12:03Z",
  "note": "refund fees",
  "nonce": "f3a9c1"
}
```

`token` is `seq + 1` at claim time, written in the same CAS. `expires` is
advisory and only says when a takeover is allowed without `--force`. `base` is
informational, for "main moved since you claimed" hints, and is not used for
safety.

**Lock additions** (all optional, so an older stoic ignores them; caveat in
4.7):

```json
{
  "version": 1,
  "roots": ["."],
  "files": [ ... ],
  "defs":   [{"name": "money", "file": "billing.stoic", "hash": "…"}],
  "fences": {"billing": {"token": 41, "holder": "agent-b"}},
  "tests":  [{"id": "invoice_total", "file": "billing.stoic", "target": "invoice",
              "reads": ["money"], "hash": "…", "own": "…", "summary": "…"}]
}
```

- `defs`: a hash per named definition (resolved), so verify can say *which
  element* changed, not just "the spec of billing.stoic changed".
- `target`: replaces parsing the summary to find a test's segment.
- `reads`: definitions outside the target's own subtree that the hash
  includes (reuse sources), usually empty. This lets verify and `stoic
  segments` report cross-segment edges from the trusted lock without
  recompiling the base revision.
- `fences`: the claim token under which each segment was last relocked.

**Merge driver (opt-in, local):** `stoic init --merge-driver` writes
`[merge "stoic"] driver = stoic merge-lock %O %A %B %P` to `.git/config` and
`stoic.lock merge=stoic` to **`.git/info/attributes`**. The versioned
`.gitattributes` keeps `stoic.lock merge=binary`, because a clone without the
driver config would otherwise get conflict markers in JSON (checked above).

### 4.2 Commands

```sh
stoic segments [--lock L]               # segments, their elements and test counts, live claims,
                                        # and reuse edges between segments ("cart reads billing.money")
stoic claim SEG... --as NAME [--ttl 2h] [--note TEXT] [--affects SEG...]
                                        # all-or-nothing, never waits; prints token
stoic claims                            # live and expired claims
stoic release SEG... --as NAME          # also run by CI after merge
stoic claim SEG --as NAME --take-over   # coordinator: new, higher token; the old holder is fenced out
stoic lock PATHS --as NAME              # scoped relock (section 4.4)
stoic verify RESULTS --against REF      # with stoic.segments present: STALE / SCOPE checks + attribution
stoic brief FILES --as NAME             # adds "you own …; you may not change …" to the contract
stoic merge-lock O A B P                # git merge driver
```

`--as` can also come from `STOIC_AGENT`. An orchestrator sets it per worktree.
When `stoic.segments` exists, `stoic lock` without an identity fails with a
bad argument naming `--as`, so a weak agent doesn't fall back to the
whole-lock relock by default.

**`stoic claim` algorithm:**

1. `git fetch origin stoic-claims` (when the repo has a remote).
2. Read the tree at the tip `OLD`.
3. Check: every requested segment is unclaimed, expired with `--take-over`,
   or held by the same NAME (renewal keeps the token). `--affects` targets
   must also be unclaimed or explicitly granted.
4. Write the new blobs and tree, then `commit-tree -p OLD`.
5. `git update-ref refs/heads/stoic-claims NEW OLD`, the local CAS.
6. `git push origin NEW:refs/heads/stoic-claims` without force. A rejection
   means someone else won: fetch, re-check, retry once, then fail.
7. After a network error, fetch and look for the nonce before retrying
   (ZooKeeper's missed-reply case).

Without a remote, step 5 alone is the CAS, and it is shared by every worktree
of the repo.

### 4.3 Why the token works

The token comes from `seq` in the claims tree, and every change to the tree
is a CAS on one ref, so tokens are unique and increasing on that remote.
`stoic lock --as` stamps `fences[seg] = token`. On the protected branch, CI
accepts a change to segment S only if `fences[S]` is greater than base's
`fences[S]` and equals the live claim's token. A taken-over (zombie) holder
has a lower token, so it fails the second check before the new holder merges
and the first one after. That is Kleppmann's argument, with the protected
branch as the storage server. Fences are per segment, so merges in other
segments don't invalidate anyone.

### 4.4 Lock rules (`stoic lock --as NAME`)

1. Compile as usual. Compute the new `defs` and `tests`. Diff against the
   current lock (read under the existing guard).
2. Map every changed definition and test to a segment, using `target` and
   the segments file.
3. If anything changed is outside NAME's live claims (plus `affects`
   grants), refuse and write nothing. List each item, with the definition's
   file and line, and with "changed through `money`" for reuse impact.
4. If a test in NAME's segment reads a definition of another segment whose
   current hash differs from the lock (that segment is mid-edit by its
   holder), refuse. This is the read-set validation that stops A from
   freezing B's work in progress.
5. Write: entries of NAME's segments recomputed, all others copied from the
   current lock, and `fences[seg]` set to the claim token. The write is
   atomic under the guard, as before.
6. Check the claim live on the claims branch (local ref, plus a fetch when
   online). If it can't be checked offline, warn, because CI will check it.

### 4.5 Verify rules (with `stoic.segments` and `--against REF`)

On top of the existing checks:

- **STALE (fails).** A segment changed relative to REF whose fence isn't
  higher than REF's, or doesn't match the live claim's token. An expired but
  not taken-over claim still verifies; expiry alone never fails anything.
- **SCOPE (fails).** A changed definition or test whose segment the working
  lock doesn't fence. This covers hand-edited locks and relocks without
  `--as`.
- **Combination drift.** After a merge, a test whose recomputed hash equals
  neither side's locked hash is reported as "changed only when both branches
  were combined". Using `own` it can name the definitions responsible.
- **Attribution (no new failure).** Every FAILED, WRONG, MISSING and DRIFT
  line gets `(segment billing, held by agent-b)`. When `--as NAME` is given,
  the verdict line splits counts into "yours" and "others'".

CI recipe: the existing one, plus segments:

- Run on the merge-queue branch (`merge_group` trigger) with `--run` and
  `--against <base sha>`.
- Then, on merge, `stoic release` for the PR's claims, a CAS commit to
  `stoic-claims` by the CI identity.
- CODEOWNERS covers `stoic.segments` and the workflow.

### 4.6 What a weak agent sees

The messages are written for an agent that will do exactly the last
instruction it reads. Each one states what happened, what not to do, and one
next action.

Claim refused:

```text
error: billing is claimed by agent-a (claim 39, since 10:02, until 12:02; note "refund fees").
Don't edit billing's elements (invoice, money, tax) or their tests.
Next: stop and report "billing is held by agent-a (claim 39)".
```

Scoped relock refused:

```text
error: agent-b holds cart (claim 40); this relock would also change what agent-b doesn't hold:
  ~ money (segment billing, held by agent-a, claim 39): its definition changed (spec/billing.stoic:14)
  ~ 12 tests of `invoice` (segment billing): changed through `money`
Undo your edits outside cart (see: git diff spec/billing.stoic), then relock.
If your task needs `money` changed, stop and report: "cart needs a change to `money` (billing, agent-a)".
nothing was locked
```

Freezing someone else's work in progress:

```text
error: test `checkout_total` (cart, yours) reuses `money` (billing), which agent-a is changing now
(its spec differs from stoic.lock); relocking would freeze their unfinished change into your tests.
Next: relock after billing is relocked, or report "cart waits on billing".
nothing was locked
```

Zombie PR in CI:

```text
STALE    segment billing: relocked under claim 39 (agent-a), but claim 39 was taken over by claim 41
         (agent-c, 10:52). These billing changes can't merge.
         Next: stop; report "my claim 39 on billing was taken over".
```

Someone else's test broke:

```text
FAILED   invoice_total: expected fee 30, observed 31  (segment billing, held by agent-a)
...
NOT verified: 40/41 locked tests passed; 1 failing test isn't yours (billing).
Don't edit it or its spec. Fix your code so it passes, or report its ID and owner.
```

In the last case, a WRONG line that names the value tells the agent what
changed. Naming the owner tells it the failing test is not its own to "fix".

### 4.7 Failure modes

| failure | what happens | mitigation |
|---|---|---|
| agent crashes holding a claim | the claim stays until expiry | Expiry lets the coordinator `--take-over` without `--force`. The fence makes the dead agent's late PR harmless. Release on merge is done by CI, not the agent. |
| clock skew | `expires` is judged by the reader's clock, and commit times are forgeable anyway | Expiry only gates takeover convenience. Safety is the fence, which uses no clock. Don't add lock-delay, since there are no servers that can't check fences. |
| agent ignores claims and edits a spec | nothing local can stop it | SCOPE/STALE fail in CI. The brief warns up front. |
| agent relocks without `--as`, or with an old stoic | refused when the segments file exists. An old stoic rewrites the lock *without* `defs`/`fences`, since it drops unknown fields on write. | Verify treats a missing fence as unfenced, so SCOPE fails safe. Everyone sharing a lock should run the same stoic version. |
| agent forges `--as other` or steals a claim on the branch | not prevented, because identities aren't authenticated | Audit: CI can check that each `stoic-claims` commit changes one claim and increments `seq`. Real prevention needs per-agent credentials (signed commits, per-agent tokens). Out of scope; the threat model is mistakes. |
| two agents in one worktree | the scoped relock keeps their entries apart (rule 4.4.5); results files can still clash | Keep the worktree-per-agent advice. |
| push race on the claims branch | non-ff rejection | Retry once, then fail. Never wait in a loop (no herd, no livelock). |
| push succeeded but the reply was lost | the retry sees its own claim | The nonce. |
| merge driver not installed in a clone | `merge=binary` from the versioned attributes, as before | Driver only via `.git/info/attributes`. |
| merge driver runs while `.stoic` files are still conflicted | the driver merges entries by key without compiling | Verify recomputes after resolution, so the driver result is only a starting point. |
| network filesystem | the guard caveats in the README still apply | Claims don't use file locks at all. |
| shallow CI checkout | the claims branch is missing | Same error style as `--against`: `git fetch origin stoic-claims`. |
| offline agent | can't confirm the claim | Local ref CAS still works across worktrees. CI is the authority. |
| claims branch force-pushed or deleted | tokens could repeat | Ruleset: block force-push and deletion. Verify fails if `seq` on the branch is below the highest fence in the base lock. |

### 4.8 Enforceable vs advisory

| mechanism | where | strength |
|---|---|---|
| `stoic lock --as` scope refusal | agent's machine | advisory: helps honest, confused agents; bypassed by hand edits or old binaries |
| claims CAS (`update-ref`, ff push) | local repo, remote | atomic and linearizable per remote; anyone with push access can write any claim |
| fences, SCOPE, STALE in `verify --against <base sha>` | CI, required check | **enforceable**, if branch protection, a required check, CODEOWNERS on `stoic.segments`/workflow/lock, and a ruleset on `stoic-claims` are all in place |
| full-suite `--run` on the merge-queue branch | CI | **enforceable** for anything a test observes, including runtime cross-segment breakage |
| identity of an agent | anywhere | not authenticated: a string (`--as`, branch name). Attribution, not security |
| coupling not in hashes (references, code) | — | only as test failures; no ownership check can see it |

## 5. Alternatives rejected

1. **OS locks (`flock`) or `O_EXCL` lockfiles held for a whole task.** They
   live as long as a process, or forever after a crash. They don't reach other
   clones, machines or CI, and they need stale-lock guessing. Keep `flock`
   only for the millisecond guard.
2. **Claims inside `stoic.lock`.** Every claim would become a lock change
   needing review and conflicting in git, and coordination would get mixed
   into the approval record. The lock should stay "what was approved", plus
   the fence stamp of whoever relocked.
3. **One global lock version as the fencing token.** Every merge would
   invalidate every other agent's token, serializing all agents. That is
   Cursor's 20-to-3 collapse.
4. **Per-field or per-test ownership.** A field's rules are in every test of
   its element, and tests are derived from their targets. Ownership at those
   grains guarantees collisions on hashes.
5. **Per-file ownership as the primary key.** It doesn't match what hashes
   depend on: reuse crosses files and a file holds many definitions. Kept as
   a layout lint and for CODEOWNERS.
6. **CRDT for specs or the lock.** CRDTs guarantee convergence, not
   correctness; CodeCRDT still saw 5–10% semantic conflicts. The lock is
   derived, so merging it as a CRDT is meaningless.
7. **`merge=union` or hand merges of the lock.** They produce duplicate IDs
   and stale hashes, which the README already forbids.
8. **Leases (TTL) as the safety mechanism.** Clocks jump and processes pause
   (Kleppmann, Gray & Cheriton). TTL is kept only as a takeover hint.
9. **A coordination daemon (etcd, ZooKeeper, a Stoic server).** It is real
   infrastructure against "everything is files in git", and a git ref already
   gives a linearizable CAS per remote. Revisit only if push rates on the
   claims branch become a bottleneck.
10. **Peer self-claiming as the primary mode.** Cursor's agents forgot to
    release and became risk-averse. Claude Code's task status lags. Claims are
    made by the orchestrator, and release is done by CI on merge. Workers only
    pass `--as`.
11. **Letting a claim holder relock without human review.** That breaks
    Stoic's core promise, "only a person can loosen a test". Claims decide
    *who may propose* a relock, not whether it needs review (open question 4).
12. **Waiting for a claim (blocking acquire).** Waiting brings deadlock,
    herds and wasted tokens. Claims fail fast and the coordinator schedules.

## 6. Order of building (cheapest first)

0. **Attribution.** `stoic.segments`, `target` and `reads` in the lock, owner
   names on verify lines, `stoic segments` with reuse edges, and
   `brief --as`. No new failure modes, and a weak agent sees "not your test"
   at once. Pair it with a documented merge-queue recipe (full suite on the
   merged result).
1. **Scoped relock.** `defs`, `stoic lock --as` with rules 4.4.1–5 against a
   *local* claims file. This fixes the shared-worktree "relocks over each
   other" problem even without claims.
2. **Claims and fences.** The `stoic-claims` branch, `claim`/`release`/
   `--take-over`, STALE and SCOPE in verify, and the CI release step.
3. **Merge driver** and combination drift.

## 7. Open questions

1. **Hosting.** Will GitHub (and others) accept agent pushes to a
   ruleset-protected `stoic-claims` branch at the needed rate (a commit per
   claim, renewal and release)? Could a custom ref namespace avoid branch
   noise?
2. **Identity in CI.** How does CI know which agent a PR belongs to: a branch
   name convention (`agent/<name>/…`), a PR label, or the fence holder alone?
   With fences, CI may not need identity at all, since the fence names the
   holder and the token proves currency.
3. **Cross-segment policy.** Is the strict default (refuse, then coordinator
   grants `--affects`) too rigid in practice? How often reuse edges cross
   segments in real specs (`spec/` here, and other projects') would settle it.
4. **Review.** Should a relock inside a valid claim still need a person?
   Before this design, any relock failed `--against`. Perhaps a per-segment policy
   (`billing: … review=owner`), but that weakens the main guarantee.
5. **Implementation code ownership.** Should segments also list code paths
   (`paths: src/billing/**`) to generate CODEOWNERS and catch an agent
   editing another segment's code? Stoic doesn't otherwise know which code
   implements which element.
6. **Nested segments.** Can a nested element be its own segment (IX on the
   parent)? It is deferred; top-level only is simpler and probably enough.
7. **Base compilation.** Is storing `reads` in the lock better than compiling
   the base revision through `git show`? It is cheaper, but it is one more
   thing a hand edit can falsify; verify recomputes the working side anyway.
8. **`F_FULLFSYNC`.** Should the lock write on macOS use it? It costs latency
   on every relock, and the gain only shows on power loss.
9. **Do weak agents follow these messages?** The design bets on short,
   imperative, owner-naming errors. That needs measuring with small models.

## Sources

Databases
- Gray, Lorie, Putzolu, Traiger, *Granularity of Locks* (1975): https://www.cs.purdue.edu/homes/bb/cs542-20Spr/readings/cc/granularity-locks.pdf ; summary https://blog.acolyer.org/2016/01/05/granularity-of-locks/
- Berenson et al., *A Critique of ANSI SQL Isolation Levels* (1995): https://arxiv.org/abs/cs/0701157 ; summary https://blog.acolyer.org/2016/02/24/a-critique-of-ansi-sql-isolation-levels/
- Ports & Grittner, *Serializable Snapshot Isolation in PostgreSQL* (2012, builds on Cahill et al. 2008): https://arxiv.org/abs/1208.4179
- PostgreSQL serialization failure handling: https://www.postgresql.org/docs/15/mvcc-serialization-failure-handling.html ; SSI wiki https://wiki.postgresql.org/wiki/SSI
- Kung & Robinson, *On Optimistic Methods for Concurrency Control* (1981): https://www.eecs.harvard.edu/~htk/publication/1981-tods-kung-robinson.pdf
- Rosenkrantz, Stearns, Lewis (1978): https://dblp1.uni-trier.de/rec/journals/tods/RosenkrantzSL78.html
- Mohan et al., ARIES (1992): https://research.ibm.com/publications/aries-a-transaction-recovery-method-supporting-fine-granularity-locking-and-partial-rollbacks-using-write-ahead-logging
- Lock escalation: https://support.microsoft.com/kb/323630 ; https://sqlperformance.com/2022/09/sql-performance/lock-escalation-threshold-part-1

Distributed coordination
- Kleppmann, *How to do distributed locking* (2016): https://martin.kleppmann.com/2016/02/08/how-to-do-distributed-locking.html
- Burrows, *The Chubby lock service* (2006): https://research.google/pubs/pub27897/ ; https://devmahmud.github.io/distributed-systems-field-guide/docs/chubby/locks-sequencers-and-lock-delays
- Gray & Cheriton, *Leases* (1989): https://www.andrew.cmu.edu/course/15-440/assets/READINGS/gray1989.pdf ; https://blog.acolyer.org/2014/10/31/leases-an-efficient-fault-tolerant-mechanism-for-distributed-file-cache-consistency/
- ZooKeeper recipes: https://zookeeper.apache.org/doc/current/recipes
- etcd API: https://etcd.io/docs/v3.5/learning/api/

OS and filesystems
- flock(2): https://man7.org/linux/man-pages/man2/flock.2.html
- fcntl locking / OFD locks: https://man7.org/linux/man-pages/man2/F_SETLK.2const.html ; https://www.gnu.org/software/libc/manual/2.30/html_node/Open-File-Description-Locks.html
- open(2) O_EXCL and NFS: https://dyn.manpages.debian.org/jessie/manpages-dev/open.2.en.html ; https://www.sourceware.org/ml/libc-help/2010-01/msg00002.html
- Dan Luu, *Files are fraught with peril*: https://danluu.com/deconstruct-files/ ; LWN https://lwn.net/Articles/667807/
- macOS fsync / F_FULLFSYNC: https://developer.apple.com/library/archive/documentation/System/Conceptual/ManPages_iPhoneOS/man2/fsync.2.html ; https://sqlite.org/forum/info/b94afa45dda82aae8cbf49f9d511a00b332870fc926cba18954acd889bbfb7cd

Version control and builds
- gitattributes (merge drivers): https://git-scm.com/docs/gitattributes
- git-update-ref: https://git-scm.com/docs/git-update-ref ; git-push: https://git-scm.com/docs/git-push
- beads: https://github.com/steveyegge/beads ; https://pkg.go.dev/github.com/steveyegge/beads@v0.24.3
- Kleppmann & Beresford, *A Conflict-Free Replicated JSON Datatype*: https://arxiv.org/abs/1608.03960
- Pugachev, *CodeCRDT* (2025): https://arxiv.org/abs/2510.18893
- Cho & Lee, *AgentRoom* (2026): https://arxiv.org/abs/2608.23740
- Bazel hermeticity: https://bazel.build/basics/hermeticity
- GitHub CODEOWNERS: https://docs.github.com/en/repositories/managing-your-repositorys-settings-and-features/customizing-your-repository/about-code-owners
- Gerrit code-owners: https://gerrit.googlesource.com/plugins/code-owners/+/HEAD/resources/Documentation/how-to-use.md
- Not Rocket Science Rule: https://eluvk.github.io/readings/nrsr.html ; GitHub merge queue https://docs.github.com/en/enterprise-server@3.16/pull-requests/collaborating-with-pull-requests/incorporating-changes-from-a-pull-request/merging-a-pull-request-with-a-merge-queue
- Shen et al., merge conflicts study: https://par.nsf.gov/servlets/purl/10515782

Multi-agent systems
- Cursor, *Scaling long-running autonomous coding*: https://cursor.com/blog/scaling-agents
- Carlini, *Building a C compiler with a team of parallel Claudes*: https://www.anthropic.com/engineering/building-c-compiler
- Claude Code agent teams: https://code.claude.com/docs/en/agent-teams.md
- Anthropic, *How we built our multi-agent research system*: https://www.anthropic.com/engineering/multi-agent-research-system
- Cognition, *Don't Build Multi-Agents*: https://cognition.ai/blog/dont-build-multi-agents ; *Multi-Agents: What's Actually Working*: https://cognition.com/blog/multi-agents-working
- MCP Agent Mail: https://github.com/Dicklesworthstone/mcp_agent_mail
- Cemri et al., *Why Do Multi-Agent LLM Systems Fail?*: https://arxiv.org/abs/2503.13657
