/-
Scenario generation for the Rust conformance test (decision 13).

`traces.json` covers every transition `(state, event)` of every state reachable from the two
initial timers under `alphabet`: breadth-first search from the initial states extends each
state only the first time it is reached, and each trace is the shortest event path to a state
followed by one more event. `step` depends only on the state, so a Rust `transition()` that
agrees with every trace agrees with the model on every event sequence over this alphabet.
-/
import Lean.Data.Json
import Std.Data.HashMap
import SealTimer.Model

namespace SealTimer
open Lean

/-- Two command hashes suffice to tell the current command from a previous one. -/
def alphabet : List Event :=
  [.approve 1, .approve 2, .editCommand 1, .editCommand 2, .due, .start, .exit .ok,
   .exit .fail, .exit .timeout, .retryDue, .pause, .resume]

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

def Event.toJson : Event → Json
  | .approve h => Json.mkObj [("approve", h)]
  | .editCommand h => Json.mkObj [("editCommand", h)]
  | .due => "due"
  | .start => "start"
  | .exit k => Json.mkObj [("exit", k.toJson)]
  | .retryDue => "retryDue"
  | .pause => "pause"
  | .resume => "resume"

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

/-- Reachable states in breadth-first order, each with its initial state and shortest path. -/
def reachable : Array (State × State × List Event) := Id.run do
  let mut seen : Std.HashMap State Unit := {}
  let mut out : Array (State × State × List Event) := #[]
  for c in inits do
    let i := State.init c
    unless seen.contains i do
      seen := seen.insert i ()
      out := out.push (i, i, [])
  let mut k := 0
  -- the state space is finite: `out` stops growing once every transition is explored
  for _ in [0:100000] do
    if h : k < out.size then
      let (i, s, p) := out[k]
      for e in alphabet do
        let s' := step s e
        unless seen.contains s' do
          seen := seen.insert s' ()
          out := out.push (i, s', p ++ [e])
      k := k + 1
    else break
  return out

/-- An active timer whose stored approval does not match its command. `step` never reaches it,
but a tampered or corrupted store could; `start` must still refuse (I1 at the transition). -/
def tamperedActive : State :=
  { phase := .active, command := some 2, approved := some 1, running := 0, failures := 0,
    retryWait := 0, last := none }

/-- Named scenarios aimed at I1 to I4 and the main paths. -/
def namedScenarios : List (String × Option Hash × List Event) :=
  [("success-path", some 1, [.approve 1, .due, .start, .exit .ok]),
   ("notify-only", none, [.due, .start, .pause, .due, .resume, .due]),
   ("i1-start-before-approval", some 1, [.start, .due, .start, .approve 1, .start]),
   ("i1-stale-approval-after-edit", some 1, [.editCommand 2, .approve 1, .start, .approve 2, .start]),
   ("i2-due-while-running-skipped", some 1, [.approve 1, .start, .due, .start, .exit .ok, .due]),
   ("i2-edit-during-run-blocks-restart", some 1,
     [.approve 1, .start, .editCommand 2, .approve 2, .start, .due, .exit .ok, .start]),
   ("i2-due-during-backoff-dropped", some 1,
     [.approve 1, .start, .exit .fail, .due, .due, .retryDue, .start, .exit .ok]),
   ("i3-backoff-then-paused", some 1,
     [.approve 1, .start, .exit .fail, .retryDue, .start, .exit .timeout, .retryDue, .start,
      .exit .fail, .retryDue, .start, .exit .fail, .start, .retryDue, .resume, .start]),
   ("i3-success-resets-failures", some 1,
     [.approve 1, .start, .exit .fail, .retryDue, .start, .exit .ok, .start, .exit .fail]),
   ("i4-edit-from-every-phase", some 1,
     [.approve 1, .editCommand 1, .approve 1, .start, .editCommand 2, .approve 2, .pause,
      .editCommand 1, .approve 1, .exit .ok, .start, .exit .fail, .editCommand 2]),
   ("pause-during-run", some 1, [.approve 1, .start, .pause, .exit .fail, .resume, .start])]

def scenarios : List (String × State × List Event) :=
  namedScenarios.map (fun (n, c, es) => (n, State.init c, es)) ++
  [("i1-tampered-store-start-refused", tamperedActive, [.start, .due, .approve 2, .start])]

def tracesJson : Json :=
  let named := scenarios.map fun (n, i, es) => traceJson (some n) i es
  let all := (reachable.toList.flatMap fun (i, _, p) =>
    alphabet.map fun e => traceJson none i (p ++ [e]))
  Json.mkObj [
    ("schema", (1 : Nat)),
    ("alphabet", Json.arr (alphabet.map Event.toJson).toArray),
    ("inits", Json.arr (inits.map fun c => Json.mkObj
      [("command", optJson Lean.toJson c), ("state", (State.init c).toJson)]).toArray),
    ("scenarios", Json.arr named.toArray),
    ("traces", Json.arr all.toArray)]

/-- One trace per line, so that diffs of the fixture stay readable. -/
def render (j : Json) : String :=
  match j with
  | .obj _ =>
    let fields := ["schema", "alphabet", "inits", "scenarios", "traces"].map fun k =>
      match j.getObjValD k with
      | .arr xs => s!"\"{k}\": [\n" ++ ",\n".intercalate (xs.toList.map (·.compress)) ++ "\n]"
      | v => s!"\"{k}\": {v.compress}"
    "{\n" ++ ",\n".intercalate fields ++ "\n}\n"
  | _ => j.compress ++ "\n"

end SealTimer
