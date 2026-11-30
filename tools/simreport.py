#!/usr/bin/env python3
# SPDX-License-Identifier: AGPL-3.0-or-later
"""Reports over `playsim`'s results `[GDE-SIM-030]`.

`playsim` runs the real Director over a copy of a pair and keeps every pick in
a results database of its own: `runs`, `passages` (the catalogue as each run
saw it) and `plays`, with a `play_counts` view joining the last two. This reads
that database, and never the pair.

    simreport.py RESULTS runs                       every run and its defaults
    simreport.py RESULTS report [--run N]           the standard report
    simreport.py RESULTS compare [N N ...]          runs side by side
    simreport.py RESULTS unrated [--run N]          not hand rated, played, by plays
    simreport.py RESULTS passages [--run N] ...     any list of passages
    simreport.py RESULTS artists [--run N]          every artist, by plays
    simreport.py RESULTS sql "SELECT ..."           anything else
    simreport.py RESULTS forget --run N             remove a run
    simreport.py snapshot SRC_DIR DEST_DIR          copy a pair for playsim

Every list takes `--csv FILE`. `--run` defaults to the newest run.

"Hand rated" is a passage whose recording has a rotation, recovery or
restraint the listener set (`listener_preferences`). An artist's own values
are counted apart, as `artist_rated`: a passage can be neither, either or both.
"""

import argparse
import csv
import os
import sqlite3
import statistics
import sys
from datetime import datetime, timedelta, timezone

from lempi_db import sqlite_uri

BUCKETS = [(0, 0), (1, 1), (2, 2), (3, 5), (6, 10), (11, 20), (21, 50), (51, None)]


def hours(v):
    """A log-scale tuning value as a readable duration `[SPEC-DIR-110]`."""
    h = 10 ** v
    if h < 48:
        return f"{h:.1f} h"
    return f"{h / 24:.1f} d"


def open_results(path, write=False):
    if not os.path.exists(path):
        sys.exit(f"no results database at {path}")
    if write:
        return sqlite3.connect(path)
    return sqlite3.connect(sqlite_uri(path), uri=True)


def pick_run(conn, run):
    if run is None:
        row = conn.execute("SELECT MAX(run_id) FROM runs").fetchone()
        if row[0] is None:
            sys.exit("the results database holds no runs")
        return row[0]
    if not conn.execute("SELECT 1 FROM runs WHERE run_id = ?", (run,)).fetchone():
        sys.exit(f"no run {run}; `runs` lists them")
    return run


def run_info(conn, run):
    conn.row_factory = sqlite3.Row
    r = conn.execute("SELECT * FROM runs WHERE run_id = ?", (run,)).fetchone()
    conn.row_factory = None
    return r


def has_column(conn, table, column):
    """Whether a results file has a column added after its first runs."""
    return any(r[1] == column for r in conn.execute(f"PRAGMA table_info({table})"))


def nearest_of(r):
    """`--nearest K` of a run; 0 for one written before the option."""
    return r["nearest"] if "nearest" in r.keys() else 0


def nearest_rule(r):
    """`--nearest K`, and how it averaged: `-` for a run without it."""
    k = nearest_of(r)
    if not k:
        return "-"
    keys = r.keys()
    weight = r["nearest_weight"] if "nearest_weight" in keys else "equal"
    mean = r["nearest_mean"] if "nearest_mean" in keys else "log"
    lift = r["untuned_artist_cooldown"] if "untuned_artist_cooldown" in keys else 1.0
    return f"{k}, {weight}, {mean}" + (f", cooldown x{lift:g} if no artist tuned" if lift != 1.0 else "")


def local_date(unix, offset_min):
    return (datetime.fromtimestamp(unix, timezone.utc) + timedelta(minutes=offset_min)).strftime("%Y-%m-%d")


def table(headers, rows, csv_path=None, aligns=None):
    """Print `rows` under `headers`, or write them to `csv_path`."""
    if csv_path:
        with open(csv_path, "w", newline="", encoding="utf-8") as f:
            w = csv.writer(f)
            w.writerow(headers)
            w.writerows(rows)
        print(f"{len(rows)} rows written to {csv_path}")
        return
    cells = [[("" if c is None else str(c)) for c in r] for r in rows]
    widths = [max([len(h)] + [len(r[i]) for r in cells]) for i, h in enumerate(headers)]
    aligns = aligns or ["<"] * len(headers)
    fmt = "  ".join(f"{{:{a}{w}}}" for a, w in zip(aligns, widths))
    print(fmt.format(*headers).rstrip())
    print("  ".join("-" * w for w in widths))
    for r in cells:
        print(fmt.format(*r).rstrip())


def clip(s, n):
    s = s or "?"
    return s if len(s) <= n else s[: n - 1] + "…"


def pct(a, b):
    return f"{100.0 * a / b:.1f}%" if b else "-"


# -- the figures every report and comparison shares ---------------------------


def figures(conn, run):
    """One run's headline numbers, over the passages not held."""
    rows = conn.execute(
        "SELECT plays, hand_rated, artist_rated FROM play_counts WHERE run_id = ? AND held = 0", (run,)
    ).fetchall()
    held = conn.execute("SELECT COUNT(*) FROM passages WHERE run_id = ? AND held = 1", (run,)).fetchone()[0]
    rated = [p for p, h, _ in rows if h]
    unrated = [p for p, h, _ in rows if not h]
    picks = sum(p for p, _, _ in rows)
    played_unrated = [p for p in unrated if p]
    by_artist = conn.execute(
        "SELECT COUNT(*) FROM plays pl JOIN passages p USING (run_id, passage_id) "
        "WHERE pl.run_id = ? GROUP BY COALESCE(p.artist, '?') ORDER BY 1 DESC LIMIT 1",
        (run,),
    ).fetchone()
    return {
        "eligible": len(rows),
        "held": held,
        "picks": picks,
        "rated": rated,
        "unrated": unrated,
        "played": sum(1 for p, _, _ in rows if p),
        "never": sum(1 for p, _, _ in rows if not p),
        "never_rated": sum(1 for p in rated if not p),
        "never_unrated": sum(1 for p in unrated if not p),
        "picks_rated": sum(rated),
        "picks_unrated": sum(unrated),
        "unrated_mean_played": statistics.mean(played_unrated) if played_unrated else 0.0,
        "unrated_median_played": statistics.median(played_unrated) if played_unrated else 0,
        "max": max((p for p, _, _ in rows), default=0),
        "top_artist": by_artist[0] if by_artist else 0,
    }


def header(conn, run):
    r = run_info(conn, run)
    label = f' "{r["label"]}"' if r["label"] else ""
    print(
        f"Run {run}{label}: {local_date(r['sim_from'], r['utc_offset_min'])} for {r['days']} days, "
        f"seed {r['seed']}, reserve {'on' if r['reserve'] else 'off'}, build {r['build']}"
    )
    print(
        f"  defaults, recording: rotation {r['rec_rotation']:.4g} ({hours(r['rec_rotation'])}), "
        f"recovery {r['rec_recovery']:.4g} ({hours(r['rec_recovery'])}), restraint {r['rec_restraint']:.4g}"
    )
    print(
        f"  defaults, artist:    rotation {r['art_rotation']:.4g} ({hours(r['art_rotation'])}), "
        f"recovery {r['art_recovery']:.4g} ({hours(r['art_recovery'])}), restraint {r['art_restraint']:.4g}"
    )
    print(f"  changed from the player's: {r['changed'] or 'nothing'}")
    if nearest_of(r):
        print(
            f"  a recording's unset values: the mean over its nearest fully tuned recordings by flavor "
            f"(K, weights, means: {nearest_rule(r)}), before the defaults (`derived_tunings`)"
        )
    if r["stopped_at"]:
        print(f"  STOPPED early at {local_date(r['stopped_at'], r['utc_offset_min'])}: found nothing to choose")
    return r


# -- commands ------------------------------------------------------------------


def cmd_runs(conn, a):
    rows = conn.execute(
        "SELECT run_id, label, created_at, days, seed, reserve, picks, changed, build FROM runs ORDER BY run_id"
    ).fetchall()
    table(
        ["run", "label", "made (UTC)", "days", "seed", "reserve", "picks", "defaults changed", "build"],
        [(r[0], r[1], r[2], r[3], r[4], "on" if r[5] else "off", r[6], r[7] or "-", r[8]) for r in rows],
        a.csv,
    )


def cmd_report(conn, a):
    run = pick_run(conn, a.run)
    r = header(conn, run)
    f = figures(conn, run)
    days = r["days"]
    n_r, n_u = len(f["rated"]), len(f["unrated"])
    print()
    print("Summary (passages not held)")
    print(f"  picks                 {f['picks']:>8,}   {f['picks'] / days:.1f} a day, {r['relaxed']:,} by the fallback")
    print(f"  radio passages        {r['radio_passages']:>8,}   {f['held']:,} held, {f['eligible']:,} eligible")
    print(f"  hand rated            {n_r:>8,}   {pct(n_r, f['eligible'])} of eligible")
    print(f"  played at least once  {f['played']:>8,}   {pct(f['played'], f['eligible'])}")
    print(f"  never played          {f['never']:>8,}   {pct(f['never'], f['eligible'])}")
    print(f"    hand rated          {f['never_rated']:>8,}   {pct(f['never_rated'], n_r)} of hand rated")
    print(f"    not hand rated      {f['never_unrated']:>8,}   {pct(f['never_unrated'], n_u)} of not hand rated")
    print(f"  plays of hand rated   {f['picks_rated']:>8,}   {pct(f['picks_rated'], f['picks'])} of picks")
    print(f"  plays of the rest     {f['picks_unrated']:>8,}   {pct(f['picks_unrated'], f['picks'])} of picks")

    print()
    print("How often each passage played")
    rows = conn.execute(
        "SELECT plays, hand_rated FROM play_counts WHERE run_id = ? AND held = 0", (run,)
    ).fetchall()
    out = []
    for lo, hi in BUCKETS:
        inb = lambda p: p >= lo and (hi is None or p <= hi)  # noqa: E731
        nr = sum(1 for p, h in rows if h and inb(p))
        nu = sum(1 for p, h in rows if not h and inb(p))
        name = str(lo) if lo == hi else (f"{lo}+" if hi is None else f"{lo}-{hi}")
        out.append((name, nr, pct(nr, n_r), nu, pct(nu, n_u), nr + nu))
    for name, sel in [("mean", statistics.mean), ("median", statistics.median)]:
        rr = [p for p, h in rows if h] or [0]
        uu = [p for p, h in rows if not h] or [0]
        out.append((name, f"{sel(rr):.2f}", "", f"{sel(uu):.2f}", "", f"{sel([p for p, _ in rows] or [0]):.2f}"))
    table(
        ["plays", "hand rated", "%", "not hand rated", "%", "all"],
        out,
        aligns=["<", ">", ">", ">", ">", ">"],
    )
    print(
        f"  not hand rated and played: {f['unrated_mean_played']:.2f} plays each on average, "
        f"median {f['unrated_median_played']}"
    )

    print()
    print(f"Most played passages, top {a.top}")
    most_played(conn, run, days, a.top, None)

    print()
    print(f"Artists by plays, top {a.top}")
    artists(conn, run, a.top, None)

    print()
    print(f"Not hand rated, played, by plays: top {a.top} (all of them: `unrated --run {run}`)")
    passages(conn, run, days, "played AND NOT hand_rated", a.top, None)


def most_played(conn, run, days, limit, csv_path):
    passages(conn, run, days, "plays > 0", limit, csv_path)


def passages(conn, run, days, where, limit, csv_path):
    derived = "derived" if has_column(conn, "passages", "derived") else "0"
    sql = (
        f"SELECT plays, hand_rated, artist_rated, {derived}, title, artist, album, rotation, recovery, "
        "restraint, uid, passage_id "
        f"FROM (SELECT *, plays > 0 AS played FROM play_counts WHERE run_id = ?) WHERE {where} "
        "ORDER BY plays DESC, artist, title"
    )
    if limit:
        sql += f" LIMIT {int(limit)}"
    rows = conn.execute(sql, (run,)).fetchall()
    if csv_path:
        table(
            ["plays", "every_days", "hand_rated", "artist_rated", "derived", "title", "artist", "album",
             "rotation", "recovery", "restraint", "uid", "passage_id"],
            [(p, round(days / p, 2) if p else None, h, ar, dv, t, ad, al, ro, rc, rs, u, pid)
             for p, h, ar, dv, t, ad, al, ro, rc, rs, u, pid in rows],
            csv_path,
        )
        return
    table(
        ["#", "plays", "every", "rated", "title", "artist", "album", "rotation", "pref"],
        [
            (i + 1, p, f"{days / p:.1f} d" if p else "-",
             ("R" if h else "-") + ("A" if ar else "-") + ("D" if dv else ""),
             clip(t, 40), clip(ad, 26), clip(al, 26), hours(ro), f"{rs:+.2f}")
            for i, (p, h, ar, dv, t, ad, al, ro, rc, rs, u, pid) in enumerate(rows)
        ],
        aligns=[">", ">", ">", "<", "<", "<", "<", ">", ">"],
    )
    print(
        "  rated: R = recording hand rated, A = an artist it credits is, "
        "D = its unset values came from flavor neighbours; pref = restraint as weighed"
    )


def artists(conn, run, limit, csv_path):
    total = conn.execute("SELECT COUNT(*) FROM plays WHERE run_id = ?", (run,)).fetchone()[0]
    sql = (
        "SELECT COALESCE(artist, '?') AS a, SUM(plays), SUM(plays > 0), COUNT(*), "
        "SUM(hand_rated), MAX(artist_rated), MAX(plays) "
        "FROM play_counts WHERE run_id = ? AND held = 0 GROUP BY a ORDER BY 2 DESC, a"
    )
    if limit:
        sql += f" LIMIT {int(limit)}"
    rows = conn.execute(sql, (run,)).fetchall()
    table(
        ["#", "plays", "share", "passages played", "of", "plays/passage", "hand rated", "artist rated",
         "most of one", "artist"],
        [
            (i + 1, p, pct(p, total), pl, n, f"{p / n:.2f}", hr, "yes" if ar else "-", mx,
             a if csv_path else clip(a, 40))
            for i, (a, p, pl, n, hr, ar, mx) in enumerate(rows)
        ],
        csv_path,
        aligns=[">", ">", ">", ">", ">", ">", ">", "<", ">", "<"],
    )


def cmd_unrated(conn, a):
    run = pick_run(conn, a.run)
    days = run_info(conn, run)["days"]
    if not a.csv:
        header(conn, run)
        print()
    passages(conn, run, days, "played AND NOT hand_rated", a.limit, a.csv)


def cmd_passages(conn, a):
    run = pick_run(conn, a.run)
    days = run_info(conn, run)["days"]
    where = ["held = 0"] if not a.held else ["held = 1"]
    if a.rated == "yes":
        where.append("hand_rated")
    elif a.rated == "no":
        where.append("NOT hand_rated")
    if a.never:
        where.append("plays = 0")
    if a.min_plays is not None:
        where.append(f"plays >= {int(a.min_plays)}")
    if a.artist:
        where.append("artist LIKE '%' || " + sqlite_quote(a.artist) + " || '%'")
    if not a.csv:
        header(conn, run)
        print()
    passages(conn, run, days, " AND ".join(where), a.limit, a.csv)


def sqlite_quote(s):
    return "'" + s.replace("'", "''") + "'"


def cmd_artists(conn, a):
    run = pick_run(conn, a.run)
    if not a.csv:
        header(conn, run)
        print()
    artists(conn, run, a.limit, a.csv)


def cmd_compare(conn, a):
    runs = a.runs or [r[0] for r in conn.execute("SELECT run_id FROM runs ORDER BY run_id")]
    for r in runs:
        pick_run(conn, r)
    cols = []
    for run in runs:
        r = run_info(conn, run)
        f = figures(conn, run)
        n_r, n_u = len(f["rated"]), len(f["unrated"])
        mt = conn.execute(
            "SELECT AVG(rotation), AVG(recovery), AVG(restraint) FROM passages "
            "WHERE run_id = ? AND held = 0 AND NOT hand_rated",
            (run,),
        ).fetchone()
        cols.append(
            [
                r["label"] or "-",
                r["changed"] or "player's",
                nearest_rule(r),
                f"{mt[0]:.3g} ({hours(mt[0])}) / {mt[1]:.3g} ({hours(mt[1])}) / {mt[2]:+.2f}",
                f"{r['rec_rotation']:.3g} ({hours(r['rec_rotation'])})",
                f"{r['rec_recovery']:.3g} ({hours(r['rec_recovery'])})",
                f"{r['rec_restraint']:.3g}",
                f"{r['art_rotation']:.3g} ({hours(r['art_rotation'])})",
                f"{r['art_recovery']:.3g} ({hours(r['art_recovery'])})",
                f"{r['art_restraint']:.3g}",
                f"{r['days']} / {r['seed']}",
                f"{f['picks']:,}",
                f"{r['relaxed']:,}",
                f"{f['played']:,}",
                pct(f["never"], f["eligible"]),
                pct(f["never_rated"], n_r),
                pct(f["never_unrated"], n_u),
                pct(f["picks_unrated"], f["picks"]),
                f"{f['unrated_mean_played']:.2f}",
                str(f["max"]),
                pct(f["top_artist"], f["picks"]),
            ]
        )
    names = [
        "label", "defaults changed", "nearest: K, weights, means", "not hand rated, mean as weighed", "rec rotation", "rec recovery", "rec restraint", "art rotation",
        "art recovery", "art restraint", "days / seed", "picks", "by the fallback", "distinct played",
        "never played", "  of hand rated", "  of not hand rated", "plays of not hand rated",
        "plays each, unrated played", "most plays of one", "most-played artist's share",
    ]
    table(["run"] + [str(r) for r in runs], [[n] + [c[i] for c in cols] for i, n in enumerate(names)], a.csv,
          aligns=["<"] + [">"] * len(runs))


def cmd_sql(conn, a):
    cur = conn.execute(a.query)
    headers = [d[0] for d in cur.description or []]
    table(headers, cur.fetchall(), a.csv)


def cmd_forget(conn, a):
    run = pick_run(conn, a.run)
    with conn:
        for t in ("plays", "passages", "runs"):
            conn.execute(f"DELETE FROM {t} WHERE run_id = ?", (run,))
    print(f"run {run} removed")


def cmd_snapshot(src, dest):
    """Copy `src`'s pair to `dest` by SQLite's backup, never a file copy
    `[SPEC-STAR-105]`: a consistent copy of a pair in use, which the player
    keeps using undisturbed."""
    os.makedirs(dest, exist_ok=True)
    for name in ("listener.db", "library.db"):
        s, d = os.path.join(src, name), os.path.join(dest, name)
        if not os.path.exists(s):
            sys.exit(f"no {name} in {src}")
        if os.path.exists(d):
            sys.exit(f"{d} exists already; a snapshot is never overwritten")
        size = os.path.getsize(s)
        print(f"copying {s} ({size / 1e6:,.0f} MB) to {d} by SQLite backup", flush=True)
        with sqlite3.connect(sqlite_uri(s), uri=True) as a, sqlite3.connect(d) as b:
            # One step: a stepped backup starts again whenever the player
            # writes between steps. Under WAL one read holds no writer back.
            a.backup(b, pages=-1)
            ok = b.execute("PRAGMA quick_check").fetchone()[0]
        a.close()
        b.close()
        if ok != "ok":
            sys.exit(f"{d}: quick_check says {ok}")
        print(f"  {d}: {os.path.getsize(d) / 1e6:,.0f} MB, quick_check ok")


def main():
    # Titles hold curly quotes and the lists clip with an ellipsis. On Windows
    # Python writes the console's code page, which Git Bash shows as `?`.
    if hasattr(sys.stdout, "reconfigure"):
        sys.stdout.reconfigure(encoding="utf-8", errors="replace")
    if len(sys.argv) > 1 and sys.argv[1] == "snapshot":
        p = argparse.ArgumentParser(prog="simreport.py snapshot", description=cmd_snapshot.__doc__)
        p.add_argument("src", help="the folder holding listener.db and library.db")
        p.add_argument("dest", help="a new folder for the copy")
        a = p.parse_args(sys.argv[2:])
        cmd_snapshot(a.src, a.dest)
        return

    p = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    p.add_argument("results", help="the results database playsim wrote (--out)")
    sub = p.add_subparsers(dest="cmd", required=True)

    def add(name, fn, run=True, csv_ok=True):
        s = sub.add_parser(name)
        s.set_defaults(fn=fn)
        if run:
            s.add_argument("--run", type=int, help="the run; the newest if absent")
        if csv_ok:
            s.add_argument("--csv", help="write the rows to this CSV file instead of printing them")
        return s

    add("runs", cmd_runs, run=False)
    s = add("report", cmd_report, csv_ok=False)
    s.add_argument("--top", type=int, default=25, help="how many rows each list shows (25)")
    s = add("unrated", cmd_unrated)
    s.add_argument("--limit", type=int, help="at most this many rows; all if absent")
    s = add("passages", cmd_passages)
    s.add_argument("--rated", choices=["yes", "no", "any"], default="any")
    s.add_argument("--never", action="store_true", help="only passages never played")
    s.add_argument("--held", action="store_true", help="the held passages instead of the eligible ones")
    s.add_argument("--min-plays", type=int)
    s.add_argument("--artist", help="artist name contains this")
    s.add_argument("--limit", type=int)
    s = add("artists", cmd_artists)
    s.add_argument("--limit", type=int, help="at most this many rows; all if absent")
    s = add("compare", cmd_compare, run=False)
    s.add_argument("runs", type=int, nargs="*", help="the runs; every run if none")
    s = add("sql", cmd_sql, run=False)
    s.add_argument("query", help="any SELECT over runs, passages, plays and the play_counts view")
    add("forget", cmd_forget, csv_ok=False)

    a = p.parse_args()
    conn = open_results(a.results, write=a.cmd == "forget")
    a.fn(conn, a)


if __name__ == "__main__":
    main()
