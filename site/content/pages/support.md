---
title: Supporting Stoic
description: Stoic is free and open source, and it will stay that way. A short note on the work behind it, what support would make possible, and how to help today.
kicker: Support
---

# Supporting Stoic

I build Stoic because I think the problem it answers is real, and growing. More and more code is written by agents working from prose, and prose can't hold anyone to anything. I wanted a small language that could: one that says what software must do, reads it back so you can see it was understood, and then checks every change against it, whoever made the change.

It's free to use, for anything. There is no paid tier, no account and no telemetry, and there won't be. A tool whose whole job is keeping promises should be able to keep a simple one of its own.

## The work

Most of it doesn't show up in a changelog. A spec language has to stay small to stay readable, so a good part of the job is weighing ideas and declining most of them, and designing the few that land carefully enough that they won't need undoing. The rest is breadth: the language server and the editor integrations, the CI workflow, reporters for the test runners people actually use. None of it is glamorous, and all of it decides whether Stoic is pleasant on a real codebase or only in a demo.

Stoic has no sponsors yet. It's made in the time I can give it.

## What support would change

Mostly, time. Time to think a change through before making it. Time for the integrations a team needs before it can rely on a tool: more editors, more CI systems, reporters for more languages. Time for the small fixes that make a tool trustworthy, which are rarely anyone's priority.

It would also keep Stoic independent. Support never buys influence over the language: nothing in it will be shaped around one company's needs because that company pays.

## How to help today

There is no way to give money yet. When there is one, it will be on this page. Until then, the help that counts most costs nothing.

[Star the repository](https://github.com/stoic-lang/stoic), so the next person fighting the same problem finds it. Use Stoic on real code, and [tell me where it broke](https://github.com/stoic-lang/stoic/issues): the spec, the command and what it printed are worth more than praise. Write a spec for something unusual and send it in. Point an agent at `stoic brief` and publish what happened, good or bad. And if you would rather fix a thing than report it, [contributions are welcome](https://github.com/stoic-lang/stoic/blob/main/CONTRIBUTING.md).

If Stoic is useful to you, or just interesting, that is how to keep it going. If you do, thank you.

To write to me about Stoic, for anything, the address is [emir@stoic-lang.org](mailto:emir@stoic-lang.org).
