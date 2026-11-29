// English strings. Another locale is another file with the same shape
// (see ./index.ts); long-form pages live as Markdown under content/.
export const en = {
  meta: {
    lang: 'en',
    dir: 'ltr',
    siteName: 'Stoic',
    tagline: 'Intent, enforced.',
    description:
      'Stoic is a small, free, open-source spec language for AI coding agents. The compiler reads your spec back in English, a lock freezes the tests, and verify holds every change to them.',
  },
  nav: {
    skip: 'Skip to content',
    primary: 'Primary',
    docs: 'Docs',
    glyphs: 'Glyphs',
    why: 'Why',
    support: 'Support',
    source: 'Source',
    theme: 'Colour theme',
    themes: { system: 'System', light: 'Light', dark: 'Dark' },
    menu: 'Menu',
  },
  ui: {
    copy: 'Copy',
    copied: 'Copied',
    pause: 'Pause',
    play: 'Play',
    replay: 'Replay',
    onThisPage: 'On this page',
    forAgents: 'For agents',
    markdown: 'Read as Markdown',
    copyForAgent: 'Copy for your agent',
    copyPage: 'Copy as Markdown',
    openIn: (name: string) => `Open in ${name}`,
    edit: 'Edit this page',
    prev: 'Previous',
    next: 'Next',
    examplesCompiled: (n: number) =>
      n === 1 ? 'The example on this page was compiled by Stoic at build time.' : `All ${n} examples on this page were compiled by Stoic at build time.`,
  },
  hero: {
    eyebrow: 'A spec language for AI coding agents',
    title: ['Intent,', 'enforced.'],
    lede:
      'Stoic is a small language for saying what software must do. The compiler reads it back to you in plain English. A lock freezes the tests. And verify holds every change to them, whoever wrote the code, or whatever did.',
    primary: 'Start in four minutes',
    secondary: 'Why it exists',
    free: 'Free and open source. One binary. No account.',
    agentLead: 'Working with a coding agent?',
    agentCta: 'Start with one prompt',
    steps: ['Write', 'Read back', 'Lock', 'Another agent’s change', 'Verify'],
    consoleLabel:
      'An animated session: a fee rule written in Stoic, read back by the compiler, locked, then another agent changes the rounding, and stoic verify reports the fee as WRONG.',
  },
  install: {
    label: 'Install Stoic',
    tabs: { unix: 'macOS & Linux', windows: 'Windows', brew: 'Homebrew', cargo: 'Cargo' },
    // the Markdown twin's names, where there are no tabs to say what each line is for
    plain: { unix: 'macOS and Linux', windows: 'Windows, in PowerShell', brew: 'Homebrew', cargo: 'Cargo' },
    // the pre-release line under the box, around the command that builds from the repository
    note: ['These work once the first release is published. Until then,', 'builds it from the repository.'],
    more: 'Other ways',
  },
  problem: {
    kicker: 'The problem',
    title: 'The suite was green. The money was wrong.',
    marquee: ['Interfaces', 'Databases', 'Infrastructure', 'Pipelines', 'Modules', 'Stacks', 'Agents', 'Teams'],
    body: [
      'Here is how it happens. An agent that can change the code can change the tests too. Another agent, working on a different ticket, changes one line of fee rounding, from half-to-even to Math.round, and updates the tests so they pass. Nothing fails. Every fee that ends in a half is now off by a cent, and the suite is green, but it no longer says what you agreed.',
      'Stoic keeps what you agreed where an agent can’t quietly change it. Its tests don’t decide what is right: they report what they observed, and the lock remembers what you said. Verify puts the two side by side, expected 52, observed 53, and the build stops until someone puts it back or a reviewer agrees it changed.',
    ],
    guaranteesLabel: 'What Stoic guarantees',
    guarantees: [
      {
        mark: '=>=',
        title: 'A locked value can’t change silently.',
        body: 'Tests report what they observed. Verify compares it with the lock and names every difference.',
        cmd: 'stoic verify --strict',
      },
      {
        mark: '▣',
        title: 'A test can’t be dropped, skipped or loosened quietly.',
        body: 'The lock changes only in a diff someone reviews, and CI checks every branch against the lock on main.',
        cmd: '--against origin/main',
      },
      {
        mark: '!',
        title: 'A rule without a test at its edge doesn’t pass.',
        body: 'Every limit needs an example on each side of it, or the gate fails and names the example to add.',
        cmd: 'untested-rule',
      },
    ],
  },
  loop: {
    kicker: 'How it works',
    title: 'Five verbs. One loop.',
    lede: 'Nothing about this asks you to change languages, frameworks or models. Stoic sits beside your code, in a file you review like code.',
    steps: [
      { verb: 'Write', cmd: 'fees.stoic', body: 'Say what it must do in a line, not a page. Rules sit on the fields they constrain; behaviour is plain words.' },
      { verb: 'Read back', cmd: 'stoic fees.stoic', body: 'The compiler answers in English. If it misread you, you find out before any code exists, not in review.' },
      { verb: 'Lock', cmd: 'stoic lock fees.stoic', body: 'The tests and the spec are frozen into stoic.lock. Only a person loosens a test, and only in a diff someone reviews.' },
      { verb: 'Build', cmd: 'stoic brief fees.stoic', body: 'Any agent, any model, any language. The brief is the exact contract it works from, every test named.' },
      { verb: 'Verify', cmd: 'stoic verify results.txt --strict', body: 'What the tests observed, against what you locked. Missing, skipped, loosened or wrong: it says so, by name.' },
    ],
  },
  glyphs: {
    kicker: 'The language',
    title: 'No keywords. Seventeen glyphs.',
    body:
      'There is no vocabulary to memorise. <button>, <service>, <pipeline> and <ledger> are all just words, and they are yours. What is fixed is a small set of glyphs, each with one job, most borrowed from things you already read: HTML’s angle brackets, a shell’s &, a pointer’s ->.',
    anatomyLabel: 'Anatomy of one line',
    cta: 'Meet all seventeen',
  },
  everywhere: {
    kicker: 'Range',
    title: 'One language for everything an agent touches.',
    lede:
      'Interfaces and databases, services and pipelines, a module’s methods and a project’s stack. The same pieces describe them all: elements are things, fields are properties, events are triggers, and handlers are plain words.',
    tabsLabel: 'Domains',
  },
  agents: {
    kicker: 'For agents',
    title: 'Cheap models. Expensive guarantees.',
    lede:
      'A frontier model can often guess what you meant. A small one can’t, and shouldn’t have to. Stoic moves the weight from the model’s judgement to the toolchain: the brief says exactly what to build, the compiler refuses contradictions before they reach anyone, and verify decides when it’s done. The contract doesn’t care which model signed it.',
    cards: [
      { title: 'The spec is the plan', cmd: 'stoic brief', body: 'A brief generated from the spec: every rule, every test ID, the verify command. Planning stops being a conversation and becomes a file.' },
      { title: 'Tests report. The lock judges.', cmd: '=>fee="52"', body: 'A checked value is reported back by the test and compared with the locked one. A test body can be wrong; its observation can’t hide.' },
      { title: 'A legitimate way to object', cmd: 'dispute ID: why', body: 'When a locked test looks wrong, an agent records a dispute instead of quietly weakening it. Verify lists disputes first, and fails until an owner settles them.' },
      { title: 'Many agents, one truth', cmd: 'stoic claim billing --as agent-a', body: 'Each part of the spec has an owner. Agents claim parts with fencing tokens that only rise, relock only what they hold, and verify says whose change broke what.' },
      { title: 'Spec first, as it’s written', cmd: 'stoic gate --install all', body: 'Agent tools ask the gate before every file write. Implementation code waits until the ticket’s spec change is locked, and a refusal names the one next step.' },
      { title: 'At home in CI', cmd: 'stoic init', body: 'An example spec, a CI workflow and a merge rule for the lock. Add --coverage, and a changed line of code that no locked test runs fails the build.' },
    ],
    cta: 'Start with an agent',
  },
  self: {
    kicker: 'Proof of work',
    title: 'This website is a Stoic spec.',
    body:
      'Its palette, typefaces, spacing, contrast, accessibility, page weight and links are locked tests. Every example on it was compiled by Stoic when the site was built. If we break a promise we made here, the build says WRONG, and we can’t ship.',
    verdictLabel: 'Last build',
    specLink: 'Read the whole spec',
  },
  open: {
    kicker: 'Free',
    title: 'Free. Open. Yours.',
    body:
      'Stoic is free to use, for anything, forever. No account, no telemetry, no server: a single binary and a file in your repository. If it stops being useful, delete the file.',
    supportTitle: 'Supporting the work',
    supportBody:
      'Stoic is made independently, in the time its author can give it, and has no sponsors yet. If it’s useful or interesting to you, the help that counts today is using it, saying where it broke, and sending in what you fixed. Support will never buy a say in the language.',
    supportCta: 'How to help',
  },
  final: {
    title: ['Say what you mean.', 'Then hold it.'],
    cta: 'Read the loop',
  },
  footer: {
    line: 'Specified in Stoic. Verified at build.',
    columns: {
      learn: 'Learn',
      project: 'Project',
      machines: 'For machines',
    },
    llms: 'llms.txt',
    llmsFull: 'llms-full.txt',
    sitemap: 'Sitemap',
    spec: 'This site’s spec',
    rights: 'Free and open source.',
  },
  notFound: {
    title: 'Nothing is locked here.',
    body: 'This page isn’t in the spec. It may have moved, or it may never have existed.',
    home: 'Back to the start',
  },
} as const;

export type Strings = typeof en;
