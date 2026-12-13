# LOG017: Library Work, to 2026-11-15

**Experiment Record — closed, continued in LOG014 · split from it 2026-12-12**

The entries of 2026-11-14 and 2026-11-15 from [LOG014](LOG014-library-work.md),
moved here by its own rule when it neared 250 lines `[LOG-LIBW-040]`, and
unchanged. What is still open, and the newest entries, are there; those of
2026-11-16 to 2026-11-25 are in [LOG018](LOG018-library-work-to-2026-11-25.md),
those of 2026-11-11 and 2026-11-12 in [LOG016](LOG016-library-work-to-2026-11-12.md),
and those of 2026-11-08 and before in
[LOG015](LOG015-library-work-to-2026-11-08.md).

> **Related:** [LOG014](LOG014-library-work.md) for how an entry is written
> and what is open · [data/README.md](../data/README.md) for where each copy
> of the pair lives

---

## 1. Entries, newest first

**`[LOG-LIBW-310]` 2026-11-15: every passage given its permanent uid, on the
hub and five nodes.** Stage A's window `[IMPL-UID-052]`, at the maintainer's
word. It ran once the fleet was caught up (§2 item 10) and every player
reported `passage_uids`.
- **Rehearsed first** on a scratch copy of the hub's catalogue. 24,443
  passages got 24,443 distinct uids in 8 s, and `lempi02w`'s patch came to
  10.5 MB, nothing but the uid columns and the empty lineage table.
- **On the hub:** `python tools/assign_passage_uids.py data/library.db
  --commit --expect 24443`. That added `passage_uid` and the birth key to
  every passage, the unique index `passages_uid`, `passage_lineage`, and
  the two triggers that refuse a passage written without a uid or a uid
  changed `[IMPL-UID-036]`. Every uid recomputed afterwards from its span
  agrees; `quick_check` ok.
- **To the nodes:** round `20261115T1348Z` carried them by the strict natural
  patch. Each node rehearsed CLEAN and committed its own passages' uids,
  `kept` 0.
- **Read on each node's own disk afterwards:** bose, lempi02w, lp3-wifi,
  lrhtpc and smartboardpc each hold 24,171 passages, every one with the
  hub's uid for it, none another and none without; `quick_check` ok.
- **Where:** the hub and those five. `teacherslounge` rehearsed CLEAN but had
  gone to sleep by the commit, and took its uids that evening in a round of
  its own (§2 item 12).
- **No row changed anything else:** no timing, no credit, no number.
- **Backup:** `data/backups/pre-passage-uids-20261115T134759Z/` (the catalogue
  as it was, without the columns), for the hub. Each node keeps the inverse
  of its commit. It goes 2026-12-15.

**`[LOG-LIBW-300]` 2026-11-15: five dangling `id_checks` rows dropped from the
hub's catalogue.** At the maintainer's word, after a rehearsal on the live
catalogue: `python tools/drop_dangling_checks.py data/library.db --commit
--expect 5`.
- **What went:** fingerprint checks of 2026-10-15 on passages 6454–6462. These
  are the *Wish You Were Here* cuts the swap of 2026-11-01 removed: *Have a
  Cigar*, *Shine On You Crazy Diamond* I–V and VI–IX, *Welcome to the
  Machine* and *Wish You Were Here*.
- **Why:** a check of a passage that no longer exists says nothing, and these
  had withheld every node's catalogue patch since 2026-11-08 (§2 item 10).
- **Measured on the hub's disk afterwards:** 12,000 `id_checks` where there
  were 12,005; passages and files unchanged at 24,443 and 7,305; no catalogue
  row names a missing passage; `quick_check` ok.
- **Where:** the hub only. The next round carries the catalogue to the nodes.
- **Backup:** `data/backups/pre-dangling-checks-20261115T002143Z/` (1.5 GB),
  with the rows in `dropped.json`. `--restore` puts them back. It goes
  2026-12-15.

**`[LOG-LIBW-290]` 2026-11-14: the copied reviews and the orphan reviews
dropped from the hub.** At the maintainer's word (the decisions of
`[IMPL-UID-902]` and `[IMPL-UID-906]`), after a rehearsal on a scratch copy of
the pair and one on the live listener. The command was `python
tools/drop_review_copies.py data/listener.db --commit --expect-copies 27
--expect-orphans 4` `[IMPL-UID-044]`.
- **What went:** the 27 `id_reviews` rows left by `[SPEC-STAR-051]`'s copying.
  9 were pending, which `apply_reviews.py --commit` would have used to rename
  nine songs. The other 18 had been applied or deferred on unrelated passages.
  The 4 orphans went too: genuine decisions of 2026-11-01 on passages 6455–6458,
  which no longer exist.
- **No catalogue row changed.**
- **Measured on the hub's disk afterwards:** 179 reviews where there were 210;
  none shares a time and none names a missing passage; the 7 originals are
  kept; nothing is pending for `apply_reviews`; `quick_check` ok.
- **Where:** the hub only. Every node still holds the 27 copies, under its own
  numbers, until the next star-sync round removes them as removals the hub's
  history evidences `[IMPL-UID-042]` (§2).
- **Backup:** `data/backups/pre-review-copies-20261114T234817Z/`, with every
  dropped row in `dropped.json`. `--restore` puts them back. It goes 2026-12-14.

---

**Traceability:** an Experiment Record per [GOV001](GOV001-document-hygiene.md);
nothing here is a requirement. Each entry traces to the tag of the tool or
rule it applied.
