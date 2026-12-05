+++
title = "Real-time reserve"
description = "flexrtd, the real-time core: it follows the TSO's aFRR setpoint second by second from a signed plan it holds, ramps to 0 when the setpoint goes missing, keeps a 1-second archive, and keeps delivering when flexpoold is gone. Sandbox only."
+++

`flexpoold` plans the day and bids the reserve. `flexrtd`, the **real-time core**, holds the day's
plan, follows the TSO's aFRR setpoint second by second and records every second. It needs nothing
from `flexpoold` while it runs.

**Sandbox only.** `flexrtd` refuses to start without a scenario. It follows a simulated TSO trace
and commands simulated batteries; it has no line to a real TSO and no command path to real devices.

## Run it

```sh
just demo                       # flexpoold on :8380, three flexrtd nodes on :8390–:8392, fresh keys
```

The demo starts `flexpoold` and a group of three cores. A one-shot `keys` service makes the key pairs once
(`flexrtd pair`) and keeps them in a volume; `docker compose -f deploy/compose.yaml down -v` forgets them. The core's
clock stands at **20:05 on 2 October** until it holds a plan. Its page says it is waiting.

1. In the desk ([localhost:8380](http://localhost:8380)), release the balancing bids in *Book*
   (<kbd>g</kbd> <kbd>b</kbd>) before the aFRR gate at 09:00 on 1 October.
2. Step on with <kbd>n</kbd> until the aFRR results are in. Within ten seconds the core fetches its
   plan and its clock starts.
3. Five minutes later, at 20:10, the scenario's TSO gap begins: the core ramps to 0, and the
   desk's *Real-time reserve* card and the core's page ([localhost:8390](http://localhost:8390))
   both say to call the TSO.
4. Stop the node that leads: `docker compose -f deploy/compose.yaml stop flexrtd-1`. Within about four seconds node 2 or
   3 leads, with the same plan, the same second and the same modes; the desk's card names it.
   `docker compose -f deploy/compose.yaml start flexrtd-1` brings node 1 back as a standby.

From a checkout, each daemon in its own terminal with the same `export`:

```sh
cargo run -p flexrtd -- pair     # .demo/flexpoold.toml and .demo/flexrtd.toml, mode 0600
export FLEXPOOL_SANDBOX_SCENARIO=examples/scenarios/demo.toml FLEXPOOL_PORTFOLIO_DIR=examples/portfolios/demo
FLEXPOOL_DESK_DIR=web/desk/dist cargo run -p flexpoold -- --config .demo/flexpoold.toml   # :8380
FLEXPOOL_SANDBOX_START=2025-10-02T20:05:00+02:00 cargo run -p flexrtd -- --config .demo/flexrtd.toml  # :8390
```

[`flexrtd.example.toml`](https://github.com/hupe1980/flexpool/blob/main/flexrtd.example.toml) has
every setting. The core needs its own copy of the portfolio, the scenario and its two keys. Its
clock starts at the beginning of the scenario's delivery day, or at `sandbox.start`, once it holds
its first plan, and then runs in real time.

## Every second

For each reserve group with aFRR, the core:

1. Takes the TSO's setpoint, bounded by the reserve awarded for the quarter hour.
2. Splits it across the group's batteries by rated power, on top of each battery's operating point
   from the plan. A battery that trips hands its share to the others.
3. Sends each battery a whole-kW setpoint.
4. Measures the reserve actually delivered and judges it against the PQ conditions' corridor:
   allowed 5 % of the award, acceptable 10 %, a new setpoint reached within 300 s.

At the end of each quarter hour it says whether the quarter passed: at least 95 % of its seconds
in the allowed band. It also states the quarter's aFRR energy to the Wh, positive and negative
apart, the way the TSO settles it:

- **requested** — the TSO's setpoint, summed over the seconds;
- **delivered** — the measured reserve;
- **accepted** — the measured reserve inside the acceptance channel: from zero to the setpoint plus
  the acceptable tolerance (10 % of the award), in the setpoint's direction. Delivery beyond it, or
  against the setpoint, is not accepted and stays in the balancing group as imbalance.

The leader journals each closed quarter once (`quarter-closed`); every node applies it, so a
takeover reports the same quarters. Reports carry the last 36 hours of quarters, and `flexpoold`
books the accepted energy into the pool's schedule ([Delivery](@/delivery.md)). The money is the
TSO's settlement (the higher of the bid and the PICASSO price) and is not computed here.

## When the setpoint goes missing

If no setpoint arrives for more than 30 seconds (`rt.setpoint_timeout_secs`, at most 30), the core
ramps the group's reserve to 0. It ramps at the award per 300 seconds, never as a jump.
`flexpoold` raises the P1 alarm *the TSO's aFRR setpoint is missing*, and the desk says to call the
TSO.

On the TSO's instruction by telephone (PQ conditions 3.2.1), a person may set a **manual
setpoint**. The core's page links to a form of its own that does not refresh, so nothing typed is
lost while the TSO is on the line. The form shows the reserve held now. A refused setpoint comes
back with what was typed and why it was refused.

- It needs a sign-in and a reason, for example whose instruction it was and when.
- It must lie within the reserve held now.
- It is refused while the TSO's setpoint is present: the TSO always has precedence.
- It ends by itself when the setpoint returns.

Each step is journaled with who did it.

The demo scenario has such a gap (`[[tso_gap]]`): RG Nord 1 loses the setpoint on 2 October from
20:10:00 to 20:10:45, inside the awarded evening block (negative aFRR from 20:00).

## When a core goes missing

The core runs as a **group**: one node per site and a small third, each with its own replica of
the journal (factlog's Raft). One node leads. Only it fetches plans, journals, reports and takes a
manual setpoint; a standby refuses one and names the leader. Every node applies what the group
committed and runs the same loop on the same plan, so a standby is at the leader's second, not
behind it.

When the leader stops or is cut off, it stops leading once its lease runs out (two seconds without
a majority), and only then do the others vote: there are never two leaders at once. The takeover
takes 3 to 4 seconds (the TSO allows 20). The new
leader journals that it took over. A node that returns, or restarts, catches up from the group
before it leads again.

A group of three that has lost one node still commits, but it has no spare: one more loss and no
node leads. The leader's page and the desk's card say so.

One node is a group of one: without `cluster.peers` there is nothing to configure.

To replace a node whose machine died, name a new node id in its place in `cluster.peers` on
every node, start the new node, and restart the others one by one. The leader changes the group;
the new node catches up before it votes. Until the group matches, every node's page says that its
`cluster.peers` and the group's voters differ. A node whose directory is lost comes back the same
way, under a new id: it has forgotten how it voted.

```toml
[cluster]
node   = 1                                       # this node's id
listen = "0.0.0.0:8490"                          # where the others reach it
peers  = "1=https://a:8490,2=https://b:8490,3=https://c:8490"
```

The lease relies on the nodes' clocks running at the same rate, not on them showing the same time.

## When flexpoold goes missing

The core keeps delivering on the plan it holds. That plan is in its own journal, so a restart
resumes it without `flexpoold`. Every plan carries its validity: past its end, reserve and
operating points go to 0. `flexpoold` raises *the real-time core has no valid plan* when that
happens while reserve is awarded. When the core's reports stop for 30 seconds, it raises *Real-time
core … is silent*. All three are P1.

## What the core trusts

The planner sits outside the core's zone, so a plan has to earn its way in. The core refuses a
plan, keeps the one it holds, and journals why, when the plan:

- Does not verify against `planning.public_key` (Ed25519 over the exact bytes, under the context
  `flexpool.rt.plan.v1`; a report is signed under `flexpool.rt.report.v1`, so neither passes for
  the other).
- Is older than the plan it holds for that day, or as old but different.
- Names a reserve group or battery that the core's own portfolio does not know.
- Gives a battery more than its rated power, or a group more reserve than its batteries.

The core opens every connection to `flexpoold` itself: it fetches plans and posts its reports.
Nothing connects to it except its operator's browser and the other nodes of its group. A node's
message to another travels signed with the core's key under `flexpool.rt.cluster.v1`, naming its
sender, its recipient and the time it was sent: a node passes it on only when it verifies, is
meant for it, comes from a voter and is less than 10 seconds off its own clock. Peers are
`https://`, or `http://` to loopback. Its pages run no script, load nothing from elsewhere, post only
to themselves and refuse to be framed (`Content-Security-Policy`, `X-Frame-Options: DENY`). A form
or a click on another site cannot become a manual setpoint, even for an operator who is signed in. Its reports are signed with its own key, and `flexpoold`
refuses one that does not verify or is not newer than the last.

## The record

- **The core's journal** (`journal.dir`): every plan accepted or refused, every lost and returned
  setpoint, every manual setpoint, every closed day. Each record is signed and chained.
- **The 1-second archive** (`archive.dir`): one CSV per reserve group and delivery day, in the PQ
  conditions' conventions (UTC, injection positive, MW with three decimals, status ON/OFF):
  target, setpoint, corridor, operating point, measured reserve, and one column per technical
  unit, never per battery. When a day closes, the file's SHA-256 goes into the journal. A changed
  byte no longer matches. The PQ conditions ask for six weeks; deleting older days is the
  operator's retention.

## In the desk

When `rt.core_public_key` is set, *Book* (<kbd>g</kbd> <kbd>b</kbd>) has *Real-time reserve*. Per
reserve group it shows the mode in words, the reserve held, how long the plan lasts, the last
fifteen minutes (corridor, setpoint, measured reserve and the TSO's target) and the last quarter's
verdict with its aFRR energy: requested, delivered, accepted. It is read only: there is no button that commands anything. When the core falls silent,
the card says that its state is unknown from here.

The core's own page, `http://127.0.0.1:8390`, shows the same per second, in German or English.
It is also where the manual setpoint is set.

## API

`flexpoold`:

| Method | Path | Answer |
|---|---|---|
| `GET` | `/api/v1/rt` | The real-time plane as the last reports show it (MCP `get_realtime`, read) |
| `GET` | `/api/v1/rt/plan?day=` | The signed plan; `x-flexpool-signature` is its Ed25519 signature. `404` without a balancing release. No MCP tool |
| `POST` | `/api/v1/rt/reports` | A signed report from the core: `204`, `401` when it does not verify, `409` when it is not newer. No MCP tool |

`flexrtd` (behind its own sign-in):

| Method | Path | Answer |
|---|---|---|
| `GET` | `/` | The status page (`?lang=de` or `en`) |
| `GET` | `/status.json` | The same as JSON |
| `GET` | `/manual?group=` | The manual-setpoint form for a reserve group |
| `POST` | `/manual` | `{group, mw, reason}` → `204`; `409` when refused, with why (`standby` on a node that does not lead) |
| `POST` | `/manual/end` | `{group}` → `204` |
| `GET` | `/healthz` | Liveness; `flexrtd health` probes it |
| `POST` | `/raft` on `cluster.listen` | A signed message from another node of the group: `401` when it does not verify, `400` when it is not addressed to this node or is stale. No sign-in: the signature is the authentication |

There is no MCP endpoint on the core. No agent reaches the control path.
