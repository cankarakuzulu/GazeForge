"""usage: flap_chain_reference.py OUT.json
The reference for flap chains: short bone chains on a garment that rest on the body and swing with the character. It
writes the test vector that every port must match (`gazeforge dress` settles chains with the Rust port in
crates/gf-api/src/tasks/flap_chain.rs; a game runtime ports the same steps).

Spec (all of it; a port follows it in this order):
- Units: metres, in the character's model space (glTF, +Y up). float64 in the reference.
- A rig is a list of chains in a fixed order, a list of links and a list of capsules.
- A chain is a root point p0 and moving points p1..pn (the heads of bones 2..n and the tail of the last bone), with
  rest lengths L0..L(n-1). The root follows the chain's parent joint and is an input of each step; it is never solved.
- A link joins two MOVING points of two chains (point index >= 1 on both) with a rest length; links hold neighbouring
  chains of one panel together, so the panel between them does not tear.
- Capsules: a list in a fixed order (left before right). Each is a segment a-b and a radius r.
- Constants: dt, iterations K, damping d, point radius pr, fallback direction u (model +Y), static and kinetic
  friction fs, fk.
- One step, with one input vector acc (the apparent acceleration in model space: gravity minus the acceleration of
  the model's frame, both turned into model space; rotational terms are not modelled, a known limit):
  1. for each chain in order, for i = 1..n: v = p_i - q_i; q_i = p_i; p_i = p_i + v * (1 - d) + acc * dt * dt
     (q starts equal to p).
  2. K times:
     a. lengths, each chain in order, root to tail: for s = 0..n-1, e = p_(s+1) - p_s, l = |e|; skip when l < 1e-12;
        c = (l - L_s) / l. s = 0: p_1 = p_1 - e * c (the root does not move, so the whole correction goes to p_1).
        s > 0: p_s = p_s + e * (c / 2); p_(s+1) = p_(s+1) - e * (c / 2).
     b. links, in order: the same rule as s > 0 (half and half) between the two linked points.
     c. capsules: each chain in order, for i = 1..n, for each capsule in order:
        t = clamp(dot(p_i - a, b - a) / dot(b - a, b - a), 0, 1); k = a + (b - a) * t; e = p_i - k; l = |e|;
        R = r + pr; when l < R:
          n = e / l if l >= 1e-12 else u; depth = R - l; y = k + n * R;
          friction against q_i (the position at the start of the step): m = y - q_i; t = m - n * dot(m, n);
          if |t| < fs * depth: y = y - t (it sticks); else if |t| > 0: y = y - t * min(fk * depth / |t|, 1);
          p_i = y. (Without friction a point on a sloped thigh slides off: the first bake hung a flap between the legs.)
- Bones from points: bone j has head p_j and tail p_(j+1). Its basis is its REST basis turned by the shortest arc from
  its rest direction to its current direction (the rest is the SETTLED rest that the asset holds, never the hung-straight
  pose the garment was made in). The shortest arc keeps the rest twist about the bone axis; that is intended for flaps.
  Arc from unit a to unit b: c = dot(a, b); when c < -1 + 1e-9, a half turn about the rest basis X axis; else
  R = I + [w]x + [w]x^2 / (1 + c), w = cross(a, b).
- A runtime steps once per fixed physics tick and refuses a rig whose dt differs from its tick (the damping is per
  step, so another step length changes the look).
- The bake settle (dress, not the runtime): roots fixed, acc = settle_acc, settle_steps steps, from a start in which
  each chain's points lie along the axis of the capsule nearest its root.

The vector: three chains (two of them linked), two capsules, a moving root, single capsule pushes (one exactly on a
capsule axis: the fallback; one past a capsule end), a lateral and a forward push; every point after every step, and
the bone bases for two poses (one with a half turn). A port matches when every number is within the file's tolerance."""
import json
import math
import sys


def sub(a, b):
    return [a[0] - b[0], a[1] - b[1], a[2] - b[2]]


def add(a, b):
    return [a[0] + b[0], a[1] + b[1], a[2] + b[2]]


def mul(a, s):
    return [a[0] * s, a[1] * s, a[2] * s]


def dot(a, b):
    return a[0] * b[0] + a[1] * b[1] + a[2] * b[2]


def cross(a, b):
    return [a[1] * b[2] - a[2] * b[1], a[2] * b[0] - a[0] * b[2], a[0] * b[1] - a[1] * b[0]]


def norm(a):
    return math.sqrt(dot(a, a))


def push(x, prev, capsules, c):
    for cap in capsules:
        a, b = cap["a"], cap["b"]
        ab = sub(b, a)
        t = min(max(dot(sub(x, a), ab) / dot(ab, ab), 0.0), 1.0)
        k = add(a, mul(ab, t))
        e = sub(x, k)
        l = norm(e)
        r = cap["radius"] + c["point_radius"]
        if l < r:
            n = mul(e, 1 / l) if l >= 1e-12 else c["fallback"]
            depth = r - l
            y = add(k, mul(n, r))
            d = sub(y, prev)
            t = sub(d, mul(n, dot(d, n)))
            tl = norm(t)
            if tl < c["friction_static"] * depth:
                y = sub(y, t)
            elif tl > 0:
                y = sub(y, mul(t, min(c["friction_kinetic"] * depth / tl, 1.0)))
            x = y
    return x


def pair(p, i, q, j, rest):
    e = sub(q[j], p[i])
    l = norm(e)
    if l < 1e-12:
        return
    k = (l - rest) / l
    p[i] = add(p[i], mul(e, k / 2))
    q[j] = sub(q[j], mul(e, k / 2))


def step(chains, links, capsules, acc, c):
    dt2 = c["dt"] * c["dt"]
    for ch in chains:
        p, q = ch["p"], ch["q"]
        for i in range(1, len(p)):
            v = sub(p[i], q[i])
            q[i] = p[i]
            p[i] = add(add(p[i], mul(v, 1 - c["damping"])), mul(acc, dt2))
    for _ in range(c["iterations"]):
        for ch in chains:
            p, L = ch["p"], ch["lengths"]
            for s in range(len(p) - 1):
                if s == 0:
                    e = sub(p[1], p[0])
                    l = norm(e)
                    if l >= 1e-12:
                        p[1] = sub(p[1], mul(e, (l - L[0]) / l))
                else:
                    pair(p, s, p, s + 1, L[s])
        for ln in links:
            pair(chains[ln["a"][0]]["p"], ln["a"][1], chains[ln["b"][0]]["p"], ln["b"][1], ln["length"])
        for ch in chains:
            for i in range(1, len(ch["p"])):
                ch["p"][i] = push(ch["p"][i], ch["q"][i], capsules, c)


def arc(a, b, rest_x):
    c = dot(a, b)
    if c < -1 + 1e-9:
        x = rest_x
        return [[2 * x[i] * x[j] - (1.0 if i == j else 0.0) for j in range(3)] for i in range(3)]
    w = cross(a, b)
    W = [[0.0, -w[2], w[1]], [w[2], 0.0, -w[0]], [-w[1], w[0], 0.0]]
    W2 = [[sum(W[i][k] * W[k][j] for k in range(3)) for j in range(3)] for i in range(3)]
    return [[(1.0 if i == j else 0.0) + W[i][j] + W2[i][j] / (1 + c) for j in range(3)] for i in range(3)]


def bone_bases(rest_points, rest_bases, points):
    out = []
    for j in range(len(points) - 1):
        a = sub(rest_points[j + 1], rest_points[j])
        b = sub(points[j + 1], points[j])
        a, b = mul(a, 1 / norm(a)), mul(b, 1 / norm(b))
        x = [rest_bases[j][i][0] for i in range(3)]
        R = arc(a, b, x)
        out.append([[sum(R[i][k] * rest_bases[j][k][m] for k in range(3)) for m in range(3)] for i in range(3)])
    return out


def basis_from(d, side):
    y = mul(d, 1 / norm(d))
    x = sub(side, mul(y, dot(side, y)))
    x = mul(x, 1 / norm(x))
    z = cross(x, y)
    return [[x[i], y[i], z[i]] for i in range(3)]


def vector():
    c = {"dt": 1 / 60, "iterations": 4, "damping": 0.1, "point_radius": 0.01, "fallback": [0.0, 1.0, 0.0],
         "friction_static": 1.0, "friction_kinetic": 0.5}
    capsules = [{"name": "FlapCollider_l", "a": [0.095, 0.0, 0.0], "b": [0.11, -0.02, 0.42], "radius": 0.075},
                {"name": "FlapCollider_r", "a": [-0.095, 0.0, 0.0], "b": [-0.11, -0.02, 0.42], "radius": 0.075}]
    chains = [
        {"name": "flap_l_in", "p": [[0.06, 0.11, 0.12], [0.06, 0.20, 0.19], [0.063, 0.0, 0.2], [0.05, 0.30, 0.20]],
         "lengths": [0.045, 0.045, 0.040]},
        {"name": "flap_l_out", "p": [[0.15, 0.11, 0.12], [0.15, 0.12, 0.17], [0.15, 0.13, 0.21], [0.15, 0.14, 0.25]],
         "lengths": [0.045, 0.045, 0.040]},
        {"name": "flap_r", "p": [[-0.10, 0.11, 0.12], [-0.10, 0.12, 0.17], [-0.10, 0.13, 0.21], [-0.10, 0.14, 0.25]],
         "lengths": [0.045, 0.045, 0.040]},
    ]
    links = [{"a": [0, i], "b": [1, i], "length": 0.09} for i in (1, 2, 3)]
    cap_l = capsules[0]
    ab = sub(cap_l["b"], cap_l["a"])
    probes = [add(cap_l["a"], mul(ab, 0.5)), cap_l["a"], add(cap_l["b"], [0.0, 0.0, 0.03]), [0.0, 0.02, 0.2],
              [0.13, 0.05, 0.2], [0.5, 0.5, 0.5]]
    nudge = [0.004, 0.003, -0.002]
    pushes = [{"point": x, "prev": add(x, nudge), "out": push(x, add(x, nudge), capsules, c)} for x in probes]
    for ch in chains:
        ch["q"] = [list(x) for x in ch["p"]]
    start = json.loads(json.dumps(chains))
    steps = 30
    out_steps = []
    for n in range(steps):
        acc = [0.0, -9.81, 0.0]
        if 8 <= n < 14:
            acc = add(acc, [0.0, 0.0, -6.0])
        if 18 <= n < 22:
            acc = add(acc, [4.0, 0.0, 0.0])
        chains[0]["p"][0] = add(start[0]["p"][0], [0.0, 0.002 * math.sin(n * 0.4), 0.0])
        roots = {ch["name"]: ch["p"][0] for ch in chains}
        step(chains, links, capsules, acc, c)
        out_steps.append({"acc": acc, "roots": roots, "after": {ch["name"]: [list(x) for x in ch["p"]] for ch in chains}})
    rest = {"points": [[0.0, 0.0, 0.0], [0.0, -0.045, 0.0], [0.0, -0.09, 0.0], [0.0, -0.13, 0.0]]}
    rest["bases"] = [basis_from(sub(rest["points"][j + 1], rest["points"][j]), [1.0, 0.0, 0.0]) for j in range(3)]
    now = [sub(x, chains[0]["p"][0]) for x in chains[0]["p"]]
    flipped = [list(x) for x in rest["points"]]
    flipped[3] = [0.0, -0.045, 0.0]
    return {"format": "gazeforge-flap-chain-vector", "version": 2, "tolerance_m": 1e-6, "constants": c,
            "capsules": capsules, "links": links, "pushes": pushes,
            "start": [{"name": ch["name"], "p": ch["p"], "lengths": ch["lengths"]} for ch in start],
            "steps": out_steps,
            "bones": [{"rest_points": rest["points"], "rest_bases": rest["bases"], "points": now,
                       "bases": bone_bases(rest["points"], rest["bases"], now)},
                      {"rest_points": rest["points"], "rest_bases": rest["bases"], "points": flipped,
                       "bases": bone_bases(rest["points"], rest["bases"], flipped)}]}


if __name__ == "__main__":
    out = vector()
    json.dump(out, open(sys.argv[1], "w", encoding="utf-8"), indent=1)
    last = out["steps"][-1]["after"]
    gap = [norm(sub(last["flap_l_in"][i], last["flap_l_out"][i])) for i in (1, 2, 3)]
    print(json.dumps({"ok": True, "out": sys.argv[1], "steps": len(out["steps"]), "linked_gaps_m": gap,
                      "flap_r_tail": last["flap_r"][-1]}))
