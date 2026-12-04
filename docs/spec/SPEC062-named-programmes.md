# SPEC062: Named Programmes

**Design Specification — Tier 2 · written 2026-10-09, from the maintainer's decisions that day · steps 1 and 4 built 2026-10-09; step 2 built 2026-10-17 for the phone, a player's own client not yet; step 3 not yet**

A node's listening day is shaped by its programme: the time slots that come on
air through the day, and the seed recordings that give each its sound. Until
now a programme was not a thing anyone could name, keep, send or receive. Each
node held eight time slots, the hub held its own, and nothing moved them: the
phone ran for two weeks with none at all, and the only remedy was a hand edit
of its listener file (FLEET001). This specification makes a programme a named
thing the hub keeps in a library, assigns to nodes and sends, and that a node
can offer back.

> **Related:** [SPEC023](SPEC023-domain-vocabulary.md) `[ENT-PROGRAMME-010]`, `[ENT-SLOT-010]`, `[ENT-SEED-010]` (the words) · [SPEC009](SPEC009-program-director.md) `[SPEC-DIR-140..185]` (what a programme does) · [SPEC049](SPEC049-mesh-membership-and-trust.md) `[SPEC-MTR-040]` (which this refines) · [SPEC046](SPEC046-star-sync.md) (which never merges a programme)

---

## 1. The maintainer's decisions, 2026-10-09

**`[SPEC-PGM-010]` A programme is a named, complete day**: its time slots and
their seeds, run whole `[ENT-PROGRAMME-010]`. Not one time slot. The word is
defined once, in SPEC023, so it cannot drift back into meaning both.

**`[SPEC-PGM-020]` The hub keeps a library of separate programmes.** Each is
stored under its own name, independent of the others, with the versions it has
had. A programme a node offers under a name the hub does not have is stored as
a new programme.

**`[SPEC-PGM-030]` An offer under a name the hub already has waits for a
person at the hub.** It is shown in Vipunen's console beside the hub's own
version, and becomes the hub's version only when someone accepts it. Accepting
is a complete replacement, never a merge of slots or seeds. The version it
replaces is kept.

**`[SPEC-PGM-040]` Each leaf node runs exactly one programme, assigned at the
hub, and follows it.** From the assignment on, every new version of that
programme is sent to the node.

**`[SPEC-PGM-050]` A node asks before its programme is replaced.** When a
programme arrives that differs from the one the node runs, the node's own
interface asks whether to replace it. Replacing is complete. Keeping its own
leaves the node as it was, and the node is not asked again about that version;
a newer one asks again. A node that runs no programme at all also asks: one
answer, and the arrival is not imposed on anyone.

**`[SPEC-PGM-060]` This refines `[SPEC-MTR-040]`, and keeps its core.**
Programmes are still each node's own, and star sync still never merges them.
What changes is the "by hand": copying is now an assignment at the hub and a
confirmation at the node, both by a person, instead of an edit of a database.

---

## 2. Identity and difference

**`[SPEC-PGM-100]` A programme's identity is its name.** Names are compared
without regard to case or surrounding space, so "Household" and "household " are
one programme; the name is shown as it was first written.

**`[SPEC-PGM-110]` "Differs" means different content, never a different
date.** A programme's content is its slots, in start-time order — name and
start of each — and each slot's seeds, as a set. Its fingerprint is
SHA-256 over that content in one canonical form. Two copies with the same
fingerprint are the same programme, wherever they came from and whenever they
were saved; a re-send of an unchanged version asks nothing.

**`[SPEC-PGM-115]` A slot's seeds are a set: their order is not content.**
The Director never reads a seed's position: for each choice it takes one seed
per artist, the least recently played, at most five, each weighted alike
`[SPEC-DIR-140]`, so a slot with more lets them take turns. The canonical form
sorts them. The first form kept their stored order, and the page offered
arrows to move them — so moving one made a programme "differ" with nothing
about what plays changed, which at step 2 would have asked a node a question
about nothing. Found by the maintainer's question, 2026-10-09; the arrows went
with it, and a fingerprint taken in the first form is refreshed when it is
next read.

**`[SPEC-PGM-120]` A version is a fingerprint the hub has kept**, numbered in
the order the hub first held it. A node records which programme it runs, the
fingerprint it runs, and where that came from: the hub's version *n*, or edited
on the node since.

**`[SPEC-PGM-125]` A slot whose seeds change is a new slot, with a new id**
(the maintainer, 2026-11-01). Every pick records the id of the slot in force
`[SPEC-DIR-190]`, and a slot's seeds are what it sounds like, so a decision
should go on naming the seeds that shaped it. An edit — the Programme page, one
seed box, or a hub programme a person accepts — that changes a slot's seeds
gives it a new id even under the same name: one above every slot now on the
node and every id `selection_decisions` records, so no recorded pick can come
to name it. (An id a deleted slot had but no pick ever recorded may be used
again — nothing names it.) A rename or a new start time keeps the id, and so does the same
seeds in another order `[SPEC-PGM-115]`. A slot held by hand keeps its hold
through a renewal; a slot removed takes its hold with it `[SPEC-DIR-185]`.

---

## 3. Where it is kept

**`[SPEC-PGM-200]` On a node, in its listener file**, beside what it already
holds there, and like it, backed up and never merged `[REQ-LIB-160]`:
- `listener_programs` and `listener_program_seeds`: the time slots and seeds of
  the programme it runs, as today `[SPEC-VOC-020]`;
- a new `listener_programme`: one row, the name, fingerprint and source of what
  it runs;
- a new `listener_programme_pending`: what has arrived and not been answered, or
  was declined, with its full content, so the question survives a restart.

**`[SPEC-PGM-210]` On the hub, in Vipunen's sidecar** (`library.console.db`),
since the library is the hub's and not any one listener's: the programmes, their
versions with full content, the offers waiting, and the assignments — which
programme each node runs, what was last sent to it, and what it last said it
runs. The hub's own player is a node like any other, assigned like the rest.

**`[SPEC-PGM-220]` Star sync leaves all of it alone.** The node tables stay
`LOCAL` in its rules, as `listener_programs` is now; the sidecar is not synced at
all.

---

## 4. How it travels

**`[SPEC-PGM-300]` Over the members' channel**, which already carries a member's
updates and the hub's roster `[SPEC-MTR-010]`, signed and per member:
- `GET /member/programme` — the current version of the programme assigned to
  this member, or nothing;
- `POST /member/programme/state` — what the member runs now, and whether it
  replaced or kept on the last arrival;
- `POST /member/programme/offer` — a programme offered to the hub.

**`[SPEC-PGM-310]` A phone asks; a player is handed it, signed.** The phone
asks the members' channel when its Mesh screen opens. A player has no client
for that channel, so the hub hands it the programme on the player's own port,
as it hands over the roster: `POST /mesh/programme`, the request signed by the
mesh key and checked as a star-sync step is (step, node, mesh, nonce, made
within ten minutes), the answer signed by the player's key and saying what it
runs and what waits. *Refined 2026-10-30, from "a member asks; the hub does not
reach in":* the hub now opens the exchange, but what arrives is still only a
question for the person there `[SPEC-PGM-050]`.

---

## 5. Where a person does it

**`[SPEC-PGM-400]` On a node: a Programme page in the player, `/programme`.**
Every node has it, in every skin and in the phone's app, since the app shows
the player's pages. It shows the programme the node runs — its name, and
whether it is the hub's version *n* or edited here — with its time slots, the
range each is on air for (from its start to the next slot's), and their
seeds, each shown as the recording, its artist and its album. A person edits
it there: the programme renamed; slots named, timed, added and removed; seeds
added by a search of the library and removed. "Offer to the household" (step 3) sends it to the hub,
under its own name or a new one.

**`[SPEC-PGM-405]` An edit can be saved as a new programme.** *The maintainer's
note, 2026-10-09.* **Save** keeps the programme's name: it is an edit of that
programme, and offered to the hub it would wait there as a replacement for the
hub's version of that name `[SPEC-PGM-030]`. **Save as a new programme…** asks
for another name, so the programme the edit started from stays unchanged
wherever else it is kept — above all in the hub's library — and the node runs
the new one, which an offer would add to the library under its own name
`[SPEC-PGM-020]`. On the node either is a complete replacement of what it runs,
and makes it the node's own (`source = 'node'`).

**`[SPEC-PGM-410]` The question is asked where the node is used.** An arrival
that differs shows a banner in the player, as a new Wi-Fi network's "Keep this
network?" does: *"The household sent Household (version 4). Replace this
node's programme?"* with the differences one tap away, slot by slot, and
**Replace** or **Keep this node's**. On the phone and the touchscreen node that
is the screen in front of someone; on a node with no screen, it waits in its
web page until someone answers.

**`[SPEC-PGM-420]` Seeds are added where a recording is heard or found.** The
shared preference panel, which opens from any linked title in now playing, the
queue and history `[SPEC-PREF-045]`, gains a row of the programme's time slots
to tick ("Seed of: ☐ Cool ☑ Mellow"), and Browse's track rows gain the same.
One panel in `core.js`, so every skin has it at once. The Programme page adds
the third way: "Add a seed…" under each slot, a search of the library by title
or artist.

*Built 2026-10-09, all three.* A seed is a recording, so only an identified
passage offers one; the search finds each recording once, however many
passages carry it, named as Browse names it, and treats `%` and `_` as text.
The page sends its whole edit with Save.

*Since 2026-11-12 the Programme page is the only one of the three.* At the
maintainer's word the panel's row of time slots was taken out, wherever the
panel opens: now playing, the queue, history and Browse. Browse's ☆ still
opens the panel, for the recording's preferences `[SPEC-PREF-045]`. The route
the boxes used, `POST /programme/seed`, one seed at a time, is kept and
tested, and no page calls it.

**`[SPEC-PGM-430]` The picker leads to the page.** Each skin's picker lists the
time slots of the programme the node runs, under its name. Its empty state,
"no programmes configured", becomes "No programme — choose one", a link to
`/programme`.

**`[SPEC-PGM-440]` On the hub: a Programmes page in Vipunen's console.** It
lists the library: each programme, its versions, and which nodes run it — the
current version, an older one, a question waiting, a version kept back, or
edited on the node. A person assigns a programme to a node there, and answers
offers: accept as the new version, keep it under a new name, or decline.

---

## 6. Moving to it

**`[SPEC-PGM-500]` The eight time slots every node has become one programme.**
The hub's set is stored as the library's first programme, version 1, named
**WKMP** — the maintainer's name for it, 2026-10-09. Each node whose slots have that fingerprint is
recorded as running it; a node whose slots differ is recorded as running its
own, unnamed until someone names or replaces it. Nothing on any node changes in
the move.

**`[SPEC-PGM-510]` Built in four steps, each usable on its own:**
1. the node: its programme recorded and named, the `/programme` page, and the
   picker's link — editing on one node, nothing travels;
2. the hub's library and console page, assignment, the members' channel, and
   the node's question — the hub's programme reaches the nodes;
3. offers from a node, and the hub's inbox;
4. seeds from the preference panel and Browse.

**`[SPEC-PGM-520]` Step 1, as built 2026-10-09.**
- The node's record is `listener_programme`, made at the first read:
  unnamed and the node's own, with the fingerprint of the slots it already
  had. Slots changed behind it, by a tool or by hand, read as the node's own.
  The player now creates the slot tables too, on a listener file that never
  went through the split.
- The fingerprint is checked against Python's standard JSON form `[SPEC-PGM-110]`:
  computed both ways over the hub's eight slots, it was the same value.
- A save is one transaction. A kept slot keeps its id, so history still
  names it — kept meaning its seeds are unchanged, since 2026-11-01
  `[SPEC-PGM-125]`. A new slot takes an id above any a slot or `selection_decisions`
  has had, never the deleted one SQLite would reuse. The running Director
  takes the new slots at its next refill, keeping its clock offset and a
  slot held by hand unless the edit removed it.
- The page is `/programme`, linked beside every skin's picker and from its
  empty state. Its start times are 24-hour text, not a locale's time picker.

**`[SPEC-PGM-530]` Step 2, as built 2026-10-17**, asked for by the maintainer
for a daily phone that had no programme and no way to get one but a hand edit.
- **The hub** (`tools/programmes.py`): the library, its versions and the
  assignments in the sidecar, `hub_programme*` tables. Its fingerprint is
  tested against the player's own example of the canonical form. A person
  keeps the hub player's programme as a version and assigns one to a node on
  the console's **programmes** page, or with the same tool's command line.
- **The channel** (`intake.py`): `GET /member/programme` and
  `POST /member/programme/state`; the offer is step 3's.
- **The node** (`programme.rs`): an arrival is held in
  `listener_programme_pending`, `LOCAL` to star sync and classified in the
  split tool's list. Content the node already runs is only recorded as the
  hub's version. **Replace** keeps the id of a slot whose name it already
  has, so history still names it; **Keep this node's** is remembered for
  that version alone. An answer names the fingerprint it saw, and is refused
  if a newer version arrived meanwhile.
- **Every skin asks**, from `core.js`; the Programme page shows the
  difference slot by slot.
- **The phone asks** when its player has started and when its Mesh screen
  opens (`Programmes.kt`), then says what it runs, for the console's view.

**`[SPEC-PGM-540]` The players' half, as built 2026-10-30** -- closing what
step 2 left open, an appliance that was assigned on the page and never heard
of it. Decided by the maintainer: the hub hands a mesh-signed programme over
the player's own port, rather than an HTTPS client in the appliance binary,
which keeps `reqwest` out of its build `[SPEC-PGM-310]`.
- **The player** (`programme_node.rs`): `/mesh/programme`, a step of
  `/mesh/*step` like `roster`, so not behind the pairing window. It holds what
  arrives as `/programme/arrival` does; a request with no programme only asks.
  `/programme/arrival`, unsigned, is now served only on a loopback-only host,
  the phone, whose app is its one caller: on a node on the network, any host
  on the LAN could otherwise put a question on its screen.
- **The hub** (`programmes.py`, through `mesh.signed_step`, which the star
  sync's steps now share): an assignment hands a player its programme at
  once; `push` hands it to every player not yet running or asked about the
  current version, and the console runs it at start and hourly. Each answer
  is recorded as a phone's report is, and each outcome is said by name -- a
  player not found on the network, or one older than the step, which answers
  it `unknown`.
- **Found first by hand, 2026-10-29:** lrhtpc, assigned WKMP, was handed it by
  posting to its unsigned `/programme/arrival` from the desktop -- which
  worked, and is the opening this closes.

The appliances take it with their next player deploy, as the maintainer
decided on 2026-10-17; no deploy is made for this alone.

**`[SPEC-PGM-545]` The hourly push also asks where an answer is owed.** A player
asked about the current version and not yet heard to answer is sent the step
with no programme, which holds nothing and only reports. Until 2026-12-04 the
push skipped it, so the Replace pressed on five players that day stood on the
console as "no answer yet" until each was pushed to by name. One heard to keep
its own is still left alone `[SPEC-PGM-050]`.
---

**Traceability:** `[SPEC-PGM-010..545]`, `[SPEC-PGM-115]` · from the maintainer's decisions of 2026-10-09 and 2026-10-30 · words in [SPEC023](SPEC023-domain-vocabulary.md) `[ENT-PROGRAMME-010]`, `[ENT-SLOT-010]`, `[ENT-SEED-010]`, `[SPEC-VOC-020]` · refines `[SPEC-MTR-040]`
