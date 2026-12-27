"""The exact, order-independent stack walk, as a MEASUREMENT (phase-557 W7f
Checkpoint 2, issue 2550 step 3).

The walk today is the deepest of a fixed set of callee orders: a heuristic
on a cyclic graph, and a lower bound on the worst order. The exact answer is
the deepest SIMPLE path from the root (each function at most once, as a
non-recursive stack never holds a frame twice). Finding it is exponential in
the size of a strongly connected component, so whether it is affordable is a
question about the SCCs, which this module measures:

- `sccs(edges, root)`: the strongly connected components reachable from the
  root (Tarjan, iterative);
- `deepest_simple(edges, frames, root, budget)`: the exact search, with an
  expansion budget. It is a DP over the condensation (the DAG of SCCs) that
  enumerates simple paths exhaustively only inside each SCC, and it reports
  how many node expansions that took, or that the budget ran out.

It ships no floor. Checkpoint 2's bar is in the phase doc.
"""

from __future__ import annotations

import time


def reachable(edges: dict[str, set[str]], root: str) -> set[str]:
    seen, stack = {root}, [root]
    while stack:
        for w in edges.get(stack.pop(), ()):
            if w not in seen:
                seen.add(w)
                stack.append(w)
    return seen


def sccs(edges: dict[str, set[str]], root: str) -> list[list[str]]:
    """Tarjan's SCCs of the subgraph reachable from `root`, iteratively, in
    reverse topological order (a component before anything that calls it)."""
    index: dict[str, int] = {}
    low: dict[str, int] = {}
    on: set[str] = set()
    st: list[str] = []
    out: list[list[str]] = []
    counter = 0
    work = [(root, iter(sorted(edges.get(root, ()))))]
    index[root] = low[root] = counter
    counter += 1
    st.append(root)
    on.add(root)
    while work:
        v, it = work[-1]
        advanced = False
        for w in it:
            if w not in index:
                index[w] = low[w] = counter
                counter += 1
                st.append(w)
                on.add(w)
                work.append((w, iter(sorted(edges.get(w, ())))))
                advanced = True
                break
            if w in on:
                low[v] = min(low[v], index[w])
        if advanced:
            continue
        work.pop()
        if work:
            u = work[-1][0]
            low[u] = min(low[u], low[v])
        if low[v] == index[v]:
            comp = []
            while True:
                w = st.pop()
                on.discard(w)
                comp.append(w)
                if w == v:
                    break
            out.append(comp)
    return out


class Budget(Exception):
    pass


# GitHub #7995 -- what this process has learned about components it could not
# finish, so a later root does not spend its whole budget on one again (the PX4
# archive's three roots reach one 298-function component).
#
# Why a hit is never wrong. Inside a component the search enumerates EVERY
# simple path from EVERY member, so the expansions it takes there, N, are fixed
# by the component's members and internal edges (`_shape`): not by the root,
# not by the frames, and not by the order Tarjan met the members in (N is a
# total over all starting members). A search that enters the component with
# headroom H (budget minus the expansions already spent) runs out inside it
# exactly when N > H. So:
#   * `_OUT_OF_REACH[shape] = R` records only what a search OBSERVED: the
#     component took more than R expansions (R = budget when it was counted
#     past a whole budget, or N - 1 when it finished inside that extension);
#   * a later search skips it only when its headroom H <= R, so N > R >= H:
#     a fresh search would also run out there, at the same `budget + 1`.
# A run-out by TIME observed nothing about N beyond the expansions it saw.
#
# Only for a component that does not hold the root, or for a caller that takes
# no partial depth (`partial=False`): otherwise the root's partial depth could
# depend on how far the search got, and nothing else of the answer does. The
# self-test checks this as a property, every answer with the memo equal to one
# without it, including two roots entering one component with different
# headroom in either order.
_OUT_OF_REACH: dict[tuple, int] = {}


def _shape(members: set[str], edges: dict[str, set[str]]) -> tuple:
    """A component's members and internal edges, in no order: the search counts
    every simple path from every member, and that total is the same whichever
    member it starts from first, so the order a root's traversal met them in
    (Tarjan's) does not change whether it fits a headroom."""
    return (frozenset(members),
            frozenset((u, w) for u in members for w in edges.get(u, ()) if w in members))


def deepest_simple(edges: dict[str, set[str]], frames: dict[str, int], root: str,
                   budget: int = 10**7, seconds: float = 120.0,
                   partial: bool = True) -> dict:
    """The deepest simple path from `root`, by frame bytes.

    Returns `{depth, expansions, seconds, finished, largest_scc, sccs}`. With
    `finished` False the budget ran out, and `depth` is the best found so
    far (a lower bound) -- or None with `partial=False`, for a caller that
    reads `depth` only from a finished search (`walk_basis`). That caller lets
    the out-of-reach memo (GitHub #7995) cover a component holding the root
    too, since only the partial depth could depend on how far it got.

    `best_out[v]` is the deepest path STARTING at v that leaves v's SCC
    immediately, computed for components in reverse topological order, so a
    component's exits are known before it is searched. Inside a component,
    every simple path from each node is enumerated, and each node on such a
    path may end the path or step out of the component to an exit."""
    comps = sccs(edges, root)
    comp_of = {v: i for i, c in enumerate(comps) for v in c}
    best_from: dict[str, int] = {}  # deepest path starting at v (exact)
    exp = 0
    t0 = time.monotonic()
    finished = True
    try:
        for ci, comp in enumerate(comps):
            members = set(comp)

            def leave(u: str) -> int:
                """Frame of u plus the deepest exit from u out of the SCC."""
                best = 0
                for w in edges.get(u, ()):
                    if comp_of.get(w) != ci:
                        best = max(best, best_from[w])
                return frames.get(u, 0) + best

            if len(comp) == 1 and comp[0] not in edges.get(comp[0], ()):
                best_from[comp[0]] = leave(comp[0])
                exp += 1
                continue
            shape = _shape(members, edges) if (root not in members or not partial) else None
            headroom = budget - exp
            if shape is not None and headroom <= _OUT_OF_REACH.get(shape, -1):
                exp = budget + 1
                raise Budget
            entered = exp
            for start in comp:
                # iterative DFS over simple paths inside the component
                best = 0
                stack = [(start, frames.get(start, 0) - frames.get(start, 0),
                          iter(sorted(w for w in edges.get(start, ()) if w in members)))]
                on = {start}
                acc = [0]  # sum of frames of the path BEFORE the top node
                while stack:
                    u, _, it = stack[-1]
                    exp += 1
                    # Past the budget the answer is "ran out" either way. For a
                    # component the memo may key, the search goes on counting
                    # until the component ALONE has taken more than a whole
                    # budget (a few thousand expansions past it), which proves
                    # it out of reach from any headroom; the answer still says
                    # `budget + 1`, as if it had stopped at once.
                    if exp > budget and (shape is None or exp - entered > budget):
                        if shape is not None:
                            _OUT_OF_REACH[shape] = max(_OUT_OF_REACH.get(shape, -1), budget)
                        exp = budget + 1
                        raise Budget
                    if (exp & 0xFFFF) == 0 and time.monotonic() - t0 > seconds:
                        if shape is not None and exp > budget:
                            _OUT_OF_REACH[shape] = max(_OUT_OF_REACH.get(shape, -1),
                                                       budget - entered)
                            exp = budget + 1
                        raise Budget
                    best = max(best, acc[-1] + leave(u))
                    nxt = None
                    for w in it:
                        if w not in on:
                            nxt = w
                            break
                    if nxt is None:
                        stack.pop()
                        on.discard(u)
                        acc.pop()
                        if not acc:
                            acc.append(0)
                        continue
                    on.add(nxt)
                    acc.append(acc[-1] + frames.get(u, 0))
                    stack.append((nxt, 0, iter(sorted(w for w in edges.get(nxt, ())
                                                      if w in members))))
                best_from[start] = best
            if exp > budget:
                # the component finished within the extension: its count is
                # exact, so it fits any headroom of at least that count
                _OUT_OF_REACH[shape] = max(_OUT_OF_REACH.get(shape, -1), exp - entered - 1)
                exp = budget + 1
                raise Budget
    except Budget:
        finished = False
    sizes = sorted((len(c) for c in comps), reverse=True)
    return {"depth": best_from.get(root) if (finished or partial) else None,
            "expansions": exp,
            "seconds": round(time.monotonic() - t0, 2), "finished": finished,
            "largest_scc": sizes[0] if sizes else 0,
            "nontrivial_sccs": sum(1 for c in comps if len(c) > 1)}


def self_test() -> list[str]:
    bad: list[str] = []

    def check(name: str, ok: bool) -> None:
        if not ok:
            bad.append(name)

    # a DAG: deepest path is root->b->c
    e = {"r": {"a", "b"}, "a": set(), "b": {"c"}, "c": set()}
    fr = {"r": 10, "a": 100, "b": 50, "c": 70}
    r = deepest_simple(e, fr, "r")
    check("a DAG's deepest path", r["depth"] == 130 and r["finished"])
    # a cycle a<->b: the simple path takes both once, then exits to the deepest
    e = {"r": {"a"}, "a": {"b", "x"}, "b": {"a", "y"}, "x": set(), "y": set()}
    fr = {"r": 1, "a": 10, "b": 20, "x": 5, "y": 100}
    r = deepest_simple(e, fr, "r")
    check("a cycle is taken once, exits to its deepest successor",
          r["depth"] == 1 + 10 + 20 + 100 and r["largest_scc"] == 2)
    # the heuristic trap: entering the cycle at b first must not hide a->b->y
    e = {"r": {"b", "a"}, "a": {"b"}, "b": {"a", "y"}, "y": set()}
    fr = {"r": 1, "a": 40, "b": 2, "y": 3}
    r = deepest_simple(e, fr, "r")
    check("the exact answer does not depend on which node of a cycle is met first",
          r["depth"] == 1 + 40 + 2 + 3)
    check("SCCs come in reverse topological order",
          [sorted(c) for c in sccs({"r": {"a"}, "a": {"b"}, "b": {"a"}}, "r")]
          == [["a", "b"], ["r"]])
    # the budget is honoured and reported
    n = 9
    e = {f"n{i}": {f"n{j}" for j in range(n) if j != i} for i in range(n)}
    e["r"] = {"n0"}
    r = deepest_simple(e, {k: 1 for k in e}, "r", budget=1000)
    check("a budget that runs out says so", not r["finished"] and r["expansions"] > 1000)

    # GitHub #7995 -- the out-of-reach memo. Two roots reach one clique from
    # different callers, so Tarjan meets its members in different orders.
    saved = dict(_OUT_OF_REACH)
    _OUT_OF_REACH.clear()
    try:
        k = 8
        e = {f"c{i}": {f"c{j}" for j in range(k) if j != i} for i in range(k)}
        e["ra"] = {"c0"}
        e["rb"] = {"x", "c5"}
        e["x"] = set()
        fr = {v: 1 for v in e}
        a1 = deepest_simple(e, fr, "ra", budget=5000)
        check("memo: the first root runs out at budget + 1",
              not a1["finished"] and a1["expansions"] == 5001 and a1["depth"] is None)
        check("memo: running out records the clique as out of reach", len(_OUT_OF_REACH) == 1)
        b1 = deepest_simple(e, fr, "rb", budget=5000)
        check("memo: a second root meeting it in another order says the same",
              {k_: v for k_, v in b1.items() if k_ != "seconds"}
              == {k_: v for k_, v in a1.items() if k_ != "seconds"})
        _OUT_OF_REACH.clear()
        ref = deepest_simple(e, fr, "rb", budget=5000)
        check("memo: and the same as with no memo",
              {k_: v for k_, v in ref.items() if k_ != "seconds"}
              == {k_: v for k_, v in b1.items() if k_ != "seconds"})
        # a component that finishes is never skipped, whatever was recorded
        _OUT_OF_REACH.clear()
        e2 = {"r": {"a"}, "a": {"b", "y"}, "b": {"a"}, "y": set()}
        f2 = {"r": 1, "a": 10, "b": 20, "y": 100}
        tiny = deepest_simple(e2, f2, "r", budget=3)
        full = deepest_simple(e2, f2, "r", budget=10**6)
        check("memo: a component that fits a larger budget is still searched",
              not tiny["finished"] and full["finished"] and full["depth"] == 1 + 10 + 100)
        # a root inside the component: its partial depth is kept by default
        _OUT_OF_REACH.clear()
        e3 = {f"c{i}": {f"c{j}" for j in range(k) if j != i} for i in range(k)}
        p1 = deepest_simple(e3, {v: 1 for v in e3}, "c0", budget=5000)
        check("memo: a root inside the component records nothing by default",
              not p1["finished"] and not _OUT_OF_REACH)
        q1 = deepest_simple(e3, {v: 1 for v in e3}, "c0", budget=5000, partial=False)
        q2 = deepest_simple(e3, {v: 1 for v in e3}, "c3", budget=5000, partial=False)
        check("memo: with partial=False it covers the root's own component",
              len(_OUT_OF_REACH) == 1 and q1["depth"] is None and q2["depth"] is None
              and q1["expansions"] == q2["expansions"] == 5001)
        # Two roots enter one clique with DIFFERENT headroom: `rf` at once,
        # `rs` only after finishing a cycle of its own (`a1 <-> a2`, which
        # Tarjan emits first because `a1` sorts before `k2`). Every pair of
        # budgets, in both root orders, so a later call meets the clique with
        # MORE headroom than the call that ran out on it as well as less: the
        # case a memo that over-claims would get wrong.
        e4 = {f"k{i}": {f"k{j}" for j in range(4) if j != i} for i in range(4)}
        e4.update({"rf": {"k0"}, "rs": {"s0"}, "s0": {"a1", "k2"},
                   "a1": {"a2"}, "a2": {"a1"}})
        f4 = {v: 1 for v in e4}
        _OUT_OF_REACH.clear()
        n_clique = deepest_simple(e4, f4, "rf", budget=10**6)["expansions"] - 1
        _OUT_OF_REACH.clear()
        n_rs = deepest_simple(e4, f4, "rs", budget=10**6)["expansions"]
        check("memo: `rs` does work before the clique that `rf` does not",
              n_rs > n_clique + 3)
        strip = lambda x: {k_: v for k_, v in x.items() if k_ != "seconds"}  # noqa: E731
        budgets = range(max(1, n_clique - 3), n_rs + 3)
        cases = 0
        for b1 in budgets:
            for b2 in budgets:
                for (r1, r2) in (("rf", "rs"), ("rs", "rf")):
                    _OUT_OF_REACH.clear()
                    got = [strip(deepest_simple(e4, f4, r1, budget=b1, partial=False)),
                           strip(deepest_simple(e4, f4, r2, budget=b2, partial=False))]
                    fresh = []
                    for r, b_ in ((r1, b1), (r2, b2)):
                        _OUT_OF_REACH.clear()
                        fresh.append(strip(deepest_simple(e4, f4, r, budget=b_, partial=False)))
                    cases += 1
                    if got != fresh:
                        check(f"memo: {r1}@{b1} then {r2}@{b2}: {got} != fresh {fresh}", False)
        check("memo: the two-root sweep ran", cases > 100)

        # The property, over many small graphs: whatever sequence of roots and
        # budgets (so headrooms) shares the memo, every answer equals a search
        # with the memo empty. Seeded, so a failure reproduces.
        import random
        rng = random.Random(7995)
        for trial in range(200):
            nodes = [f"v{i}" for i in range(rng.randint(3, 8))]
            eg = {v: {w for w in nodes if w != v and rng.random() < 0.35} for v in nodes}
            fg = {v: rng.randint(0, 9) for v in nodes}
            calls = [(rng.choice(nodes), rng.randint(1, 400), rng.random() < 0.5)
                     for _ in range(6)]
            _OUT_OF_REACH.clear()
            seq = [deepest_simple(eg, fg, r, budget=bb, partial=pp) for r, bb, pp in calls]
            for (r, bb, pp), got in zip(calls, seq):
                _OUT_OF_REACH.clear()
                ref = deepest_simple(eg, fg, r, budget=bb, partial=pp)
                if {k_: v for k_, v in got.items() if k_ != "seconds"} \
                        != {k_: v for k_, v in ref.items() if k_ != "seconds"}:
                    check(f"memo property, trial {trial}, root {r}, budget {bb}, "
                          f"partial {pp}: {got} != fresh {ref}", False)
                    break
    finally:
        _OUT_OF_REACH.clear()
        _OUT_OF_REACH.update(saved)
    return bad
