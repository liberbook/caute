# 0. *Visione* and *Obiettivi* (vision and goals)

The book's process site opens with a *Visione* (why the system is wanted and what it is expected
to bring) and *Obiettivi* (concrete goals) (p. 102). The sources here are the owner's requirement
statement and `docs/PLAN.md` ("Context").

## Vision

SimpleX Chat's classic desktop client is a JVM/Compose application. Its UI alone is about
62,000 lines, and it takes hundreds of MB of memory. SimpleX Lite should be a Linux client that
is *as light as possible*, has the same functionality as the classic client and works on the
same data. It comes in two front ends: one in the terminal, and one in a window drawn by the
program itself, with no toolkit and no web engine.

## Goals

| Id | Goal | Kind |
|---|---|---|
| G1 | Use the official chat core (`libsimplex.so`) unchanged, loaded at run time | technical constraint |
| G2 | Work on the classic app's data (`~/.local/share/simplex`, prefix `simplex_v1`) and settings, and never let both programs open the database at once | functional + safety |
| G3 | Text chat and file exchange first, with the classic app's behaviour | functional (release 1) |
| G4 | A terminal UI and a custom-drawn GUI, both in Rust, sharing all screen logic | functional + structural |
| G5 | Calls not now, but the architecture must leave a place for them | evolution |
| G6 | Clean architecture: layers separated by interfaces, domain models, SOLID, design patterns where they solve a real problem | structural (non-functional) |
| G7 | Lightness: small memory, fast start, a short dependency list | non-functional (efficiency) |

Goal G7 has a known limit, stated in `docs/PLAN.md`: the Haskell core (61 MB, GHC runtime) is
loaded whichever UI runs, so it dominates memory and start-up time. The plan says its own figures
are "expectations, not measurements". This documentation does not measure them either.
