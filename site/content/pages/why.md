---
title: Prose doesn't bind
description: Why Stoic exists. Agents read our intentions as prose, and prose can't refuse anything. An argument for specifications that the toolchain, not the model, holds.
kicker: Why Stoic
---

# Prose doesn't bind

There is a strange gap at the centre of how we now build software. We've handed more and more of the writing to AI agents, and we direct them almost entirely in prose: a prompt, a ticket, a README, a carefully kept requirements document. Prose is a wonderful medium for intent. It's a terrible medium for holding anyone to it.

The trouble isn't that agents misread prose. Mostly, they read it well. The trouble is what happens *after* it's read. Prose has no way to say "no". It can't notice that the code drifted from it last Tuesday, and it can't tell the difference between a rule that was deliberately changed and one that was quietly worn away. Once it has been read, it's done.

## Green is not the same as right

The usual answer is tests. Tests do say no. But look at who writes them now. If an agent writes the code and the tests, then the tests encode the agent's understanding, and a change to that understanding updates both at once. The suite stays green, and green starts to mean "consistent with itself" rather than "consistent with what you asked for".

Picture it. Another agent, working on a different ticket in parallel, changes fee rounding from half-to-even to `Math.round`, one line, and updates the tests to match. Everything passes. Every fee that ends in a half is off by a cent. The next agent never notices, because nothing in its world disagrees: the code, the tests and the green checkmark all tell the same story. Only the requirements disagree, and the requirements are prose.


## Moving the judgement

Stoic's answer is small and a little stubborn. Say what the software must do in a compact language a compiler can read. Have the compiler read it back to you in English, so you can see whether it understood. Then **freeze** the tests that language defines, and make every test **report what it observed** rather than merely assert it. A separate step, `stoic verify`, compares the observations with the frozen expectations.

That arrangement moves the judgement of "is this right?" out of the test body, which anyone (or anything) can edit, and into a lock that changes only in a reviewed diff. A test can be wrong. Its observation can't hide. When the fee comes back as 45 and the lock says 44, verify says so, by name, and the next agent can put it back.

## Why a language, not a format

You could do some of this with YAML and a test runner. We tried to imagine it and kept arriving at the same three needs.

First, **it has to read like intent**. The people writing specs are often deciding, not implementing. `<form #username(>=3, !" ")>` is closer to how you'd say it aloud than a schema is, and the compiler's English reading closes the remaining gap.

Second, **it has to cover everything an agent touches**: an interface, the table behind it, the service that serves it, the pipeline that ships it. Stoic has no keywords for that reason. Its seventeen glyphs say *structure*, *behaviour*, *firmness* and *tests*. All the nouns and verbs are yours.

Third, **it has to refuse things early**. A compiler can reject limits that contradict each other, an example that breaks its own rule, a test that names a field that doesn't exist, a rule that no example would catch being dropped. Every one of those refusals happens before any code is written, which is the cheapest moment there is.

## What it asks of you

Enforcement asks for something in return. Tests report what they observe instead of merely passing, and verify runs on every change. That's the trade: a little more ceremony at the point where intent becomes code, so that intent survives every change after it, by every hand.

## Cheap models, expensive guarantees

There is a second reason this matters, and it may turn out to be the bigger one. Frontier models are good at guessing what you meant. Smaller, cheaper models are not, and shouldn't have to be. When the contract is checked by the toolchain, the model's job shrinks: build what the brief says, until verify agrees. The guarantee comes from the lock, not from the model's taste.


## The name

The Stoics were interested in the line between what is up to us and what isn't. Intent is up to us. Whether a dozen agents and teammates, working in parallel on a moving codebase, will honour it next month isn't, unless something holds the line.

Stoic is that something. It's small on purpose. It's free, and it will stay free.
