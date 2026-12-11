/-
Scenario generation for the Rust conformance test (decision 13).

`traces.json` covers every transition `(state, event)` of every state reachable from the two
initial timers under `alphabet`: breadth-first search from the initial states extends each
state only the first time it is reached, and each trace is the shortest event path to a state
followed by one more event. `step` depends only on the state, so a Rust `transition()` that
agrees with every trace agrees with the model on every event sequence over this alphabet.
`loadChecks` pairs states with `State.valid` and `State.normalize` for Rust's `store.rs`.
-/
import Lean.Data.Json
import Std.Data.HashMap
import SealTimer.Model

namespace SealTimer
open Lean

/-- Two command hashes suffice to tell the current command from a previous one. -/
def alphabet : List Event :=
  [.approve 1, .approve 2, .editCommand 1, .editCommand 2, .fire, .exit .ok, .exit .fail,
   .exit .timeout, .recover, .retryDue, .pause, .resume, .reuse]

/-- A notification-only timer and a timer created with command 1. -/
def inits : List (Option Hash) := [none, some 1]

def PauseReason.toJson : PauseReason → Json
  | .user => "user"
  | .failed => "failed"

def Phase.toJson : Phase → Json
  | .pending => "pending"
  | .active => "active"
  | .running => "running"
  | .retrying n => Json.mkObj [("retrying", n)]
  | .paused r => Json.mkObj [("paused", r.toJson)]

def ExitKind.toJson : ExitKind → Json
  | .ok => "ok"
  | .fail => "fail"
  | .timeout => "timeout"

def Outcome.toJson : Outcome → Json
  | .notified => "notified"
  | .success => "success"
  | .failed => "failed"
  | .timedOut => "timedOut"
  | .skippedOverlap => "skippedOverlap"
  | .skippedRetrying => "skippedRetrying"
  | .lost => "lost"

def Event.toJson : Event → Json
  | .approve h => Json.mkObj [("approve", h)]
  | .editCommand h => Json.mkObj [("editCommand", h)]
  | .fire => "fire"
  | .exit k => Json.mkObj [("exit", k.toJson)]
  | .recover => "recover"
  | .retryDue => "retryDue"
  | .pause => "pause"
  | .resume => "resume"
  | .reuse => "reuse"

def optJson {α} (f : α → Json) : Option α → Json
  | some a => f a
  | none => Json.null

def State.toJson (s : State) : Json :=
  Json.mkObj [("phase", s.phase.toJson), ("command", optJson Lean.toJson s.command),
    ("approved", optJson Lean.toJson s.approved), ("running", s.running),
    ("failures", s.failures), ("retryWait", s.retryWait), ("last", optJson Outcome.toJson s.last)]

/-- A trace: the initial state, then each event with the state the model expects after it. -/
def traceJson (name : Option String) (init : State) (es : List Event) : Json :=
  let steps := (es.foldl (fun (s, acc) e =>
      let s' := step s e
      (s', acc.push (Json.mkObj [("event", e.toJson), ("expect", s'.toJson)]))) (init, #[])).2
  Json.mkObj ((match name with | some n => [("name", Json.str n)] | none => []) ++
    [("init", init.toJson), ("steps", Json.arr steps)])

/-- Search bound. The state space is finite; `reachable.2 = false` means the bound cut the
search short, and `gen-traces` then fails instead of writing an incomplete fixture. -/
def searchBound : Nat := 100000

/-- Reachable states in breadth-first order, each with its initial state and shortest path, and
whether the search saturated. -/
def reachable : Array (State × State × List Event) × Bool := Id.run do
  let mut seen : Std.HashMap State Unit := {}
  let mut out : Array (State × State × List Event) := #[]
  for c in inits do
    let i := State.init c
    unless seen.contains i do
      seen := seen.insert i ()
      out := out.push (i, i, [])
  let mut k := 0
  for _ in [0:searchBound] do
    if h : k < out.size then
      let (i, s, p) := out[k]
      for e in alphabet do
        let s' := step s e
        unless seen.contains s' do
          seen := seen.insert s' ()
          out := out.push (i, s', p ++ [e])
      k := k + 1
    else break
  return (out, k == out.size)

/-- An active timer whose stored approval does not match its command. `step` never reaches it,
but a tampered or corrupted store could; `fire` must still refuse (I1 at the transition), and
loading demotes it (`State.normalize`). -/
def tamperedActive : State := State.mk .active (some 2) (some 1) 0 0 0 none

/-- Named scenarios aimed at I1 to I4, crash recovery and the main paths. -/
def namedScenarios : List (String × Option Hash × List Event) :=
  [("success-path", some 1, [.approve 1, .fire, .exit .ok]),
   ("notify-only", none, [.fire, .pause, .fire, .resume, .fire, .exit .ok, .recover]),
   ("i1-fire-before-approval", some 1, [.fire, .approve 1, .fire]),
   ("i1-stale-approval-after-edit", some 1, [.editCommand 2, .approve 1, .fire, .approve 2, .fire]),
   ("i2-concurrent-fire-skipped", some 1, [.approve 1, .fire, .fire, .exit .ok, .fire]),
   ("i2-edit-during-run-blocks-restart", some 1,
     [.approve 1, .fire, .editCommand 2, .approve 2, .fire, .exit .ok, .fire]),
   ("i2-fire-during-backoff-dropped", some 1,
     [.approve 1, .fire, .exit .fail, .fire, .fire, .retryDue, .fire, .exit .ok]),
   ("i3-backoff-then-paused", some 1,
     [.approve 1, .fire, .exit .fail, .retryDue, .fire, .exit .timeout, .retryDue, .fire,
      .recover, .retryDue, .fire, .exit .fail, .fire, .retryDue, .resume, .fire]),
   ("i3-success-resets-failures", some 1,
     [.approve 1, .fire, .exit .fail, .retryDue, .fire, .exit .ok, .fire, .exit .fail]),
   ("i4-edit-from-every-phase", some 1,
     [.approve 1, .editCommand 1, .approve 1, .fire, .editCommand 2, .approve 2, .pause,
      .editCommand 1, .approve 1, .exit .ok, .fire, .exit .fail, .editCommand 2]),
   ("pause-during-run", some 1, [.approve 1, .fire, .pause, .exit .fail, .resume, .fire]),
   ("crash-recover-running", some 1, [.approve 1, .fire, .recover, .recover, .retryDue, .fire]),
   ("crash-recover-orphan", some 1, [.approve 1, .fire, .editCommand 2, .recover, .approve 2, .fire]),
   ("spawn-failure", some 1, [.approve 1, .fire, .exit .fail]),
   ("reuse-notify-only", none, [.fire, .reuse, .fire, .reuse, .pause, .reuse, .resume, .reuse]),
   ("reuse-command-needs-reapproval", some 1,
     [.approve 1, .fire, .exit .ok, .reuse, .fire, .approve 1, .fire, .exit .ok]),
   ("reuse-refused-unless-active", some 1,
     [.reuse, .approve 1, .fire, .reuse, .exit .fail, .reuse, .retryDue, .pause, .reuse, .resume,
      .reuse]),
   ("reuse-keeps-orphan-run", some 1,
     [.approve 1, .fire, .editCommand 2, .approve 2, .reuse, .approve 2, .fire, .exit .ok, .fire])]

def scenarios : List (String × State × List Event) :=
  namedScenarios.map (fun (n, c, es) => (n, State.init c, es)) ++
  [("i1-tampered-store-fire-refused", tamperedActive, [.fire, .approve 2, .fire])]

/-- Stored states for the load check: invalid ones from tampering or corruption, and valid ones
that loading must keep unchanged. -/
def loadStates : List State :=
  [tamperedActive,
   State.mk .running (some 1) (some 1) 0 0 0 none,
   State.mk (.retrying 99) (some 1) (some 1) 0 99 120 none,
   State.mk (.retrying 1) (some 1) (some 1) 0 1 60 none,
   State.mk (.paused .failed) (some 1) (some 1) 0 2 0 (some .failed),
   State.mk .active (some 1) (some 1) 2 0 0 none,
   State.mk .pending (some 1) (some 1) 0 0 0 none,
   State.mk .active none (some 1) 0 0 0 none,
   State.mk .pending none none 0 0 0 none,
   State.mk .active none none 0 4 0 (some .notified),
   State.init (some 1),
   State.init none,
   State.mk .running (some 1) (some 1) 1 2 0 (some .timedOut),
   State.mk (.retrying 2) (some 2) (some 2) 0 2 60 (some .lost),
   State.mk (.paused .failed) (some 1) (some 1) 0 4 0 (some .failed),
   State.mk (.paused .user) (some 1) (some 1) 1 0 0 none]

def loadChecksJson : List Json :=
  loadStates.map fun s => Json.mkObj
    [("state", s.toJson), ("valid", s.valid), ("normalized", s.normalize.toJson)]

def tracesJson : Json :=
  let named := scenarios.map fun (n, i, es) => traceJson (some n) i es
  let all := (reachable.1.toList.flatMap fun (i, _, p) =>
    alphabet.map fun e => traceJson none i (p ++ [e]))
  Json.mkObj [
    ("schema", (2 : Nat)),
    ("alphabet", Json.arr (alphabet.map Event.toJson).toArray),
    ("inits", Json.arr (inits.map fun c => Json.mkObj
      [("command", optJson Lean.toJson c), ("state", (State.init c).toJson)]).toArray),
    ("loadChecks", Json.arr loadChecksJson.toArray),
    ("scenarios", Json.arr named.toArray),
    ("traces", Json.arr all.toArray)]

/-- One trace per line, so that diffs of the fixture stay readable. -/
def render (j : Json) : String :=
  match j with
  | .obj _ =>
    let fields := ["schema", "alphabet", "inits", "loadChecks", "scenarios", "traces"].map fun k =>
      match j.getObjValD k with
      | .arr xs => s!"\"{k}\": [\n" ++ ",\n".intercalate (xs.toList.map (·.compress)) ++ "\n]"
      | v => s!"\"{k}\": {v.compress}"
    "{\n" ++ ",\n".intercalate fields ++ "\n}\n"
  | _ => j.compress ++ "\n"

end SealTimer
