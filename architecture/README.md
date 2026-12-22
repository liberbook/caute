# SimpleX Lite: architecture documentation

This folder documents the architecture of SimpleX Lite as it is on the `master` branch (commit
`46d4fa5`). It follows the method of A. Natali and A. Molesini, *Costruire sistemi software:
dai modelli al codice* ("Building software systems: from models to code"; the PDF copy in
`book/Indice-Natali.pdf`). Page numbers are the book's printed page numbers. The PDF page
number is the printed number + 4.

The code was written before these models. In the book, models come first and code follows.
Here they were reconstructed afterwards from the sources and checked against them. Every type,
function, file and dependency named on a diagram exists on `master`. [12-assessment.md](12-assessment.md)
explains what that order of work means for the result.

## The method in one page

The book's reference process, *un percorso di riferimento* ("a reference path", p. 96-131), is
iterative. Its phases and artefacts, in the book's order, are:

| Phase (book's term) | English | Artefact it produces | Question it answers | File here |
|---|---|---|---|---|
| *Visione*, *Obiettivi* (p. 102) | vision, goals | why the system exists | Why build it? | [00-vision-and-goals.md](00-vision-and-goals.md) |
| *Requisiti*, *analisi dei requisiti* (p. 104-110) | requirements and their analysis | customer's text, glossary, use cases with scenarios, non-functional requirements | What must it do, in the customer's words? | [01-requirements.md](01-requirements.md) |
| (part of the requirements, p. 102, 106) | first domain model | entities with their rules as operations | Which things does the problem talk about? | [02-domain-model.md](02-domain-model.md) |
| *Analisi del problema* (p. 111-114) | problem analysis | *architettura logica* (logical architecture): structure, interaction, behaviour, with no technology; abstraction gap | Which parts does the problem itself suggest, and how do they talk? | [03-problem-analysis.md](03-problem-analysis.md) |
| *Analisi dei rischi*, *piano di lavoro* (p. 114-118) | risk analysis, work plan | critical parts, what is built first | What can go wrong, and in what order do we build? | [03-problem-analysis.md](03-problem-analysis.md#36-analisi-dei-rischi-risk-analysis) |
| *Piano di collaudo* (p. 115-117) | test plan | expected stimulus/response for each logical part, written before design | How will we know each part works? | [04-test-plan.md](04-test-plan.md) |
| *Progetto* (p. 118-128): the layers | design: the layered architecture | Layers pattern, the dependency rule, mapping onto crates | Which layer is which crate, and do the dependencies obey the rule? | [05-design-layers.md](05-design-layers.md) |
| *Progetto*: structure | design: structure per layer | class diagrams of ports, use cases, state, presenter, gateway, composition root | Which types, and who depends on whom? | [06-design-structure.md](06-design-structure.md) |
| *Progetto*: interaction | design: interaction | sequence diagrams of the main flows; threads | Who calls whom, on which thread? | [07-design-interaction.md](07-design-interaction.md) |
| *Progetto*: behaviour | design: behaviour | state machines from the real enums | Which states exist, and what moves between them? | [08-design-behaviour.md](08-design-behaviour.md) |
| *Progetto* (end), *Deployment* (p. 52-54, 131) | components and deployment | component diagram, deployment diagram, files on disk | What runs where, and what does it touch? | [09-components-and-deployment.md](09-components-and-deployment.md) |
| *(design) pattern* (p. 86-92, 123-128) | design patterns | catalogue: problem, participants, evidence | Which patterns are really there? | [10-patterns.md](10-patterns.md) |
| *Collaudo*, traceability (p. 105, 129-131) | testing, traceability | requirement → use case → model → code → test | Where is each requirement realised and tested? | [11-traceability.md](11-traceability.md) |
| (not in the book) | assessment | conformance and gaps | How close is the project to the method? | [12-assessment.md](12-assessment.md) |

Three ideas of the book shape every page:

1. **Three dimensions.** *"Sia nella fase di analisi che in quella di progetto"* ("in analysis
   as in design"), a system is seen as *struttura* (its parts), *interazione* (how the parts
   exchange information) and *comportamento* (how the whole and each part behave) (p. 41).
   Structure uses class, package, component and deployment diagrams. Interaction uses sequence
   diagrams. Behaviour uses state machines and activity diagrams (p. 36, 42-86). Each important
   subsystem below is given all three views.
2. **Logical before concrete.** The *architettura logica* is *"senza alcun riferimento alle
   tecnologie realizzative"* ("without any reference to the implementing technologies", p. 111).
   It is drawn as a package diagram (p. 49) and refined by design into components and code
   (p. 52-53).
3. **Layers.** *"L'architettura di un sistema software risulta quasi fisiologicamente articolata
   in una sequenza di layer verticali ed orizzontali"* ("a software system's architecture is,
   almost by nature, divided into a sequence of vertical and horizontal layers", p. 113). The
   vertical layers are *entità* (entities), *presentazione* (presentation) and *applicazione* /
   *controllo* (application / control), after Jacobson's entity–boundary–control. The horizontal
   layers are the application level, *servizi di base* (basic services), *piattaforma di
   supporto* (support platform) and the operating system (p. 114). In design, POSA4's Layers
   pattern gives *Presentazione, Processi di business, Oggetti di business, Infrastruttura,
   Accesso* (presentation, business processes, business objects, infrastructure, access; p. 125).

## How to read the diagrams

Diagrams are Mermaid code blocks. They render on GitLab, GitHub and in most Markdown viewers.
Mermaid has no UML use-case or package diagram, so those two are drawn as `flowchart`s using
the conventions below. The PlantUML source follows each of them in a collapsed `<details>`
block. All Mermaid blocks were rendered with mermaid-cli 11.4.2 while this folder was written.

### Legend

| Notation | Meaning |
|---|---|
| `<<entity>>` | domain entity with identity (`sx-domain`) |
| `<<value object>>` | immutable value without identity (`sx-domain`) |
| `<<port>>` | interface (Rust trait) owned by the application layer |
| `<<use case>>` | application-layer use case type (one action) |
| `<<adapter>>` | implements a port on a technology (core, D-Bus, files, processes) |
| `<<fake>>` | in-memory implementation for tests and `--demo` |
| `<<view model>>` | presentation type that holds ready-to-draw state |
| `<<facade>>` | hides a complex subsystem behind one handle |
| `<<event>>` | value describing something that happened (`DomainEvent`) |
| `<<composition root>>` | the only place where concrete types are chosen |
| `<<decorator>>` | wraps an object that implements the same port |
| `..|>` in class diagrams | realises (implements) a trait |
| `-->` in class diagrams | uses / holds a reference to |
| `..>` in class diagrams, dashed arrow in flowcharts | depends on (compile-time or logical) |
| Flowchart use-case diagrams | stadium `([...])` = use case, plain box with "actor" = actor, subgraph = system boundary, dashed arrow labelled `include` / `extend` = UML relation |
| Flowchart package diagrams | subgraph = package or layer, box = crate, dashed arrow = dependency (`A -.-> B`: A depends on B) |

Rust has no classes. A `struct` or `enum` with its `impl` is drawn as a class, and a `trait` as
an `<<interface>>`/`<<port>>`. A lifetime-parameterised use case such as `SendMessage<'a>` is
written without the lifetime.

## Scope and a note on work in progress

This documents `master`. A branch, `ui-styles`, is being developed in the same checkout. It
plans a **style seam** with three interface styles (bubbles, normal, minimal), a **key-mode
state machine** and a **slash-command registry**, touching `crates/simplex-lite/src/view/`,
`sx-presentation`, `sx-ui` and `sx-draw`. Its details are still changing, and nothing from it is
drawn here. When it is merged, check sections 3-4 of [06-design-structure.md](06-design-structure.md)
and [08-design-behaviour.md](08-design-behaviour.md) first.

## Sources used

- The book, read in full: text extraction for every page, with the pages on layers, logical
  architecture and the worked example (PDF 113-118, 127-132, 151-157) also checked as page
  images, because the extraction loses italic and bold words and all figures.
- `README.md`, `docs/ARCHITECTURE.md`, `docs/PLAN.md`, `docs/RULES.md` at `master`.
- The sources of all 15 crates at `master`, and `cargo tree -p <crate> --depth 1 --edges normal`
  for each crate.
