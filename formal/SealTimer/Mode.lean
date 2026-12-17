/-
Mode-transition rules of the single app (NET-02, decision D3): `local`, `client` or `server`.

Outside the model: the network, the real managed obligations (the model only counts them), the
settings file. One `modeStep` is one requested change. A rejected step leaves the state
unchanged (the `Out` carries the unchanged state), so Rust applies a result only when it is `ok`.
`pending` is unbounded here; the cap 2 exists only for the fixture search (`modeCap`).
-/
import Lean.Data.Json

namespace SealTimer
open Lean

inductive Mode where
  | «local» | client | server
  deriving DecidableEq, Repr

/-- Runtimes started by a mode: (server runtime, client runtime). -/
def Mode.runs : Mode → Bool × Bool
  | .«local» => (false, false)
  | .client => (false, true)
  | .server => (true, false)

inductive ModeEvent where
  /-- The user applies a mode in the settings. -/
  | switch (target : Mode)
  /-- A managed occurrence is displayed (an obligation to confirm it). -/
  | arrive
  /-- The user confirms one displayed occurrence and its confirmation reaches the server. -/
  | confirm
  /-- The user acknowledges the offline impact of stopping the server. -/
  | ackServerStop
  /-- Emergency discard of the managed relationship (`관리 관계 파기·미확인`). -/
  | abandon
  deriving DecidableEq, Repr

inductive ModeReject where
  /-- Leaving `client` while obligations are pending. -/
  | pendingObligations
  /-- Leaving `server` without the acknowledgement. -/
  | serverStopUnconfirmed
  | notClient
  | notServer
  /-- `confirm` or `abandon` with no pending obligation. -/
  | nothingPending
  deriving DecidableEq, Repr

structure ModeState where
  mode : Mode
  /-- Managed obligations (displayed, unconfirmed, or confirmation not yet delivered). -/
  pending : Nat
  /-- Some obligations were discarded by `abandon`; they are never counted as confirmed. -/
  abandoned : Bool
  serverStopAck : Bool
  deriving DecidableEq, Repr

/-- First run of the app: `local`, nothing pending. -/
def ModeState.init : ModeState := ⟨.«local», 0, false, false⟩

/-- `reject = none` means the step succeeded and `state` is the new state. -/
structure ModeOut where
  reject : Option ModeReject
  state : ModeState
  deriving DecidableEq, Repr

def ModeOut.ok (s : ModeState) : ModeOut := ⟨none, s⟩
def ModeOut.rejected (s : ModeState) (r : ModeReject) : ModeOut := ⟨some r, s⟩

def modeStep (s : ModeState) : ModeEvent → ModeOut
  | .switch t =>
    if t = s.mode then .ok s
    else if s.mode = .client ∧ s.pending ≠ 0 then .rejected s .pendingObligations
    else if s.mode = .server ∧ s.serverStopAck = false then .rejected s .serverStopUnconfirmed
    else .ok { s with mode := t, serverStopAck := false }
  | .arrive =>
    if s.mode ≠ .client then .rejected s .notClient
    else .ok { s with pending := s.pending + 1 }
  | .confirm =>
    if s.mode ≠ .client then .rejected s .notClient
    else if s.pending = 0 then .rejected s .nothingPending
    else .ok { s with pending := s.pending - 1 }
  | .ackServerStop =>
    if s.mode ≠ .server then .rejected s .notServer
    else .ok { s with serverStopAck := true }
  | .abandon =>
    if s.mode ≠ .client then .rejected s .notClient
    else if s.pending = 0 then .rejected s .nothingPending
    else .ok { s with pending := 0, abandoned := true }

/-- Reachable from the first run through any events (rejected ones leave the state). -/
inductive ModeReachable : ModeState → Prop
  | init : ModeReachable .init
  | step {s : ModeState} (e : ModeEvent) : ModeReachable s → ModeReachable (modeStep s e).state

/-- The inductive invariant: obligations live only in `client`; an acknowledgement belongs to
the current server stay. -/
def ModeInv (s : ModeState) : Prop :=
  (s.mode ≠ .client → s.pending = 0) ∧ (s.serverStopAck = true → s.mode = .server)

theorem mode_inv_step {s : ModeState} (h : ModeInv s) (e : ModeEvent) :
    ModeInv (modeStep s e).state := by
  obtain ⟨h1, h2⟩ := h
  cases e <;> simp only [modeStep, ModeOut.ok, ModeOut.rejected] <;> (repeat' split) <;>
    simp_all [ModeInv] <;> (by_cases hc : s.mode = .client <;> simp_all)

theorem mode_reachable_inv {s : ModeState} (h : ModeReachable s) : ModeInv s := by
  induction h with
  | init => simp [ModeInv, ModeState.init]
  | step e _ ih => exact mode_inv_step ih e

/-! ## Rules of D3 -/

/-- D3 ④: switching to the current mode succeeds and changes nothing. -/
theorem mode_same_noop (s : ModeState) : modeStep s (.switch s.mode) = .ok s := by
  simp [modeStep]

/-- D3 ①: from `local` any other mode is allowed. -/
theorem mode_local_always_allowed (s : ModeState) (t : Mode) (h : s.mode = .«local») :
    (modeStep s (.switch t)).reject = none := by
  subst_vars; cases t <;> simp [modeStep, ModeOut.ok, ModeOut.rejected] <;> split <;> simp_all

/-- D3 ⑥: a managed occurrence is never displayed outside `client`. -/
theorem mode_arrive_only_client {s : ModeState} (h : s.mode ≠ .client) :
    modeStep s .arrive = .rejected s .notClient := by
  simp [modeStep, h]

/-- The mode changes only through a `switch` to the new mode. -/
theorem mode_changes_only_by_switch {s : ModeState} {e : ModeEvent}
    (h : (modeStep s e).state.mode ≠ s.mode) : e = .switch (modeStep s e).state.mode := by
  cases e <;> simp only [modeStep, ModeOut.ok, ModeOut.rejected] at h ⊢ <;> (repeat' split at h) <;> (repeat' split) <;>
    simp_all

/-! ## I1: leaving `client` with obligations is rejected; only `abandon` clears them -/

theorem i1_client_leave_rejected {s : ModeState} {t : Mode} (hc : s.mode = .client)
    (hp : s.pending ≠ 0) (ht : t ≠ .client) :
    modeStep s (.switch t) = .rejected s .pendingObligations := by
  simp [modeStep, hc, hp, ht]

/-- Leaving `client` succeeds exactly when nothing is pending. -/
theorem i1_client_leave_iff {s : ModeState} {t : Mode} (hc : s.mode = .client) (ht : t ≠ .client) :
    (modeStep s (.switch t)).reject = none ↔ s.pending = 0 := by
  have : t ≠ s.mode := by rw [hc]; exact ht
  simp only [modeStep, ModeOut.ok, ModeOut.rejected]
  (repeat' split) <;> simp_all

/-- `abandon` is the one way out: it empties `pending`, is recorded in `abandoned`, and the next
`switch` then succeeds. It never lowers a count that `confirm` would report. -/
theorem i1_abandon_unblocks {s : ModeState} {t : Mode} (hc : s.mode = .client)
    (hp : s.pending ≠ 0) (ht : t ≠ .client) :
    (modeStep s .abandon).reject = none ∧
    (modeStep (modeStep s .abandon).state (.switch t)).reject = none ∧
    (modeStep (modeStep s .abandon).state (.switch t)).state.abandoned = true := by
  simp [modeStep, hc, hp, ht, ModeOut.ok]

/-- The `abandoned` mark is never cleared (it is not a confirmation). -/
theorem i1_abandoned_sticky (s : ModeState) (e : ModeEvent) (h : s.abandoned = true) :
    (modeStep s e).state.abandoned = true := by
  cases e <;> simp only [modeStep, ModeOut.ok, ModeOut.rejected] <;> (repeat' split) <;> simp_all

/-! ## I2: outside `client` no obligation is pending -/

theorem i2_no_pending_outside_client {s : ModeState} (h : ModeReachable s)
    (hm : s.mode ≠ .client) : s.pending = 0 :=
  (mode_reachable_inv h).1 hm

/-! ## I3: the active runtimes are determined by the mode and never both on -/

theorem i3_runs_server : Mode.runs .server = (true, false) := rfl
theorem i3_runs_client : Mode.runs .client = (false, true) := rfl
theorem i3_runs_local : Mode.runs .«local» = (false, false) := rfl

theorem i3_never_both (m : Mode) : Mode.runs m ≠ (true, true) := by
  cases m <;> simp [Mode.runs]

theorem i3_runs_exact (m : Mode) :
    (Mode.runs m = (true, false) ↔ m = .server) ∧ (Mode.runs m = (false, true) ↔ m = .client) ∧
    (Mode.runs m = (false, false) ↔ m = .«local») := by
  cases m <;> simp [Mode.runs]

/-! ## I4: a rejected step leaves the state unchanged -/

theorem i4_rejected_unchanged {s : ModeState} {e : ModeEvent} {r : ModeReject}
    (h : (modeStep s e).reject = some r) : (modeStep s e).state = s := by
  cases e <;> simp only [modeStep, ModeOut.ok, ModeOut.rejected] at h ⊢ <;> (repeat' split at h) <;> (repeat' split) <;>
    simp_all

/-! ## I5: leaving `server` needs the acknowledgement, which a switch consumes -/

theorem i5_server_leave_rejected {s : ModeState} {t : Mode} (hs : s.mode = .server)
    (ht : t ≠ .server) (ha : s.serverStopAck = false) :
    modeStep s (.switch t) = .rejected s .serverStopUnconfirmed := by
  simp [modeStep, hs, ht, ha]

theorem i5_server_leave_iff {s : ModeState} {t : Mode} (hs : s.mode = .server) (ht : t ≠ .server) :
    (modeStep s (.switch t)).reject = none ↔ s.serverStopAck = true := by
  have : t ≠ s.mode := by rw [hs]; exact ht
  simp only [modeStep, ModeOut.ok, ModeOut.rejected]
  (repeat' split) <;> simp_all

/-- The acknowledgement is reset by every successful change of mode. -/
theorem i5_switch_resets_ack {s : ModeState} {t : Mode} (ht : t ≠ s.mode)
    (h : (modeStep s (.switch t)).reject = none) : (modeStep s (.switch t)).state.serverStopAck = false := by
  simp only [modeStep, ModeOut.ok, ModeOut.rejected] at h ⊢
  (repeat' split at h) <;> (repeat' split) <;> simp_all

/-- An acknowledgement exists only during a server stay, so it never carries into the next one. -/
theorem i5_ack_only_in_server {s : ModeState} (h : ModeReachable s) (ha : s.serverStopAck = true) :
    s.mode = .server :=
  (mode_reachable_inv h).2 ha

theorem i5_ack_sets {s : ModeState} (hs : s.mode = .server) :
    modeStep s .ackServerStop = .ok { s with serverStopAck := true } := by
  simp [modeStep, hs]

/-! ## Non-vacuity -/

def modeRun (f : ModeState → ModeEvent → ModeOut) (s : ModeState) (es : List ModeEvent) :
    ModeState := es.foldl (fun s e => (f s e).state) s

-- Each mode becomes active, and the runtimes follow.
example : (modeRun modeStep .init [.switch .server]).mode = .server := by decide
example : (modeRun modeStep .init [.switch .client]).mode = .client := by decide
example : (modeRun modeStep .init []).mode = .«local» := by decide
example : (modeRun modeStep .init [.switch .server]).mode.runs = (true, false) := by decide
example : (modeRun modeStep .init [.switch .client]).mode.runs = (false, true) := by decide

-- An obligation blocks leaving `client`; confirming frees it; `abandon` frees it and is marked.
example : modeRun modeStep .init [.switch .client, .arrive, .switch .«local»] =
    ⟨.client, 1, false, false⟩ := by decide
example : modeRun modeStep .init [.switch .client, .arrive, .confirm, .switch .«local»] =
    ⟨.«local», 0, false, false⟩ := by decide
example : modeRun modeStep .init [.switch .client, .arrive, .abandon, .switch .server] =
    ⟨.server, 0, true, false⟩ := by decide
-- Leaving `server` needs the acknowledgement, which the switch then consumes.
example : modeRun modeStep .init [.switch .server, .switch .«local»] = ⟨.server, 0, false, false⟩ := by
  decide
example : modeRun modeStep .init [.switch .server, .ackServerStop, .switch .«local»] =
    ⟨.«local», 0, false, false⟩ := by decide

/-- Mutant: `switch` without the guard for pending obligations. -/
def leakyStep (s : ModeState) : ModeEvent → ModeOut
  | .switch t => if t = s.mode then .ok s
      else if s.mode = .server ∧ s.serverStopAck = false then .rejected s .serverStopUnconfirmed
      else .ok { s with mode := t, serverStopAck := false }
  | e => modeStep s e

/-- Mutant: `switch` without the server acknowledgement guard. -/
def noAckStep (s : ModeState) : ModeEvent → ModeOut
  | .switch t => if t = s.mode then .ok s
      else if s.mode = .client ∧ s.pending ≠ 0 then .rejected s .pendingObligations
      else .ok { s with mode := t, serverStopAck := false }
  | e => modeStep s e

/-- The model is not vacuous: without the pending guard, I2 fails (and so I1). -/
theorem mutant_leaky_breaks_i2 :
    ∃ es, (modeRun leakyStep .init es).mode ≠ .client ∧ (modeRun leakyStep .init es).pending ≠ 0 :=
  ⟨[.switch .client, .arrive, .switch .«local»], by decide⟩

/-- Without the acknowledgement guard, `server` can be left unacknowledged (I5 fails). -/
theorem mutant_noack_breaks_i5 :
    (noAckStep ⟨.server, 0, false, false⟩ (.switch .«local»)).reject = none :=
  by decide

/-! ## Fixture `fixtures/mode.json` -/

def modeAlphabet : List ModeEvent :=
  [.switch .«local», .switch .client, .switch .server, .arrive, .confirm, .ackServerStop, .abandon]

/-- Bound on `pending` for the exhaustive search only; the rules and proofs have no cap. -/
def modeCap : Nat := 2

/-- States reachable from `init` by paths that keep `pending ≤ modeCap`, in breadth-first order. -/
def modeExplore : Nat → List ModeState → List ModeState
  | 0, seen => seen
  | n + 1, seen =>
    let next := seen.foldl (fun acc s => modeAlphabet.foldl (fun acc e =>
      let t := (modeStep s e).state
      if t.pending ≤ modeCap && !acc.contains t then acc ++ [t] else acc) acc) seen
    if next.length = seen.length then seen else modeExplore n next

def modeStates : List ModeState := modeExplore 32 [.init]

/-- The search closed: every successor is in the set or exceeds the cap. -/
def modeClosed : Bool :=
  modeStates.all fun s => modeAlphabet.all fun e =>
    let t := (modeStep s e).state
    modeCap < t.pending || modeStates.contains t

instance : DecidablePred ModeInv := fun s => by unfold ModeInv; infer_instance

example : modeClosed = true := by decide +kernel
example : modeStates.length = 12 := by decide +kernel
example : modeStates.all (fun s => decide (ModeInv s)) = true := by decide +kernel

def Mode.toJson : Mode → Json
  | .«local» => "local"
  | .client => "client"
  | .server => "server"

def ModeReject.toJson : ModeReject → Json
  | .pendingObligations => "pendingObligations"
  | .serverStopUnconfirmed => "serverStopUnconfirmed"
  | .notClient => "notClient"
  | .notServer => "notServer"
  | .nothingPending => "nothingPending"

def ModeEvent.toJson : ModeEvent → Json
  | .switch t => Json.mkObj [("switch", t.toJson)]
  | .arrive => "arrive"
  | .confirm => "confirm"
  | .ackServerStop => "ackServerStop"
  | .abandon => "abandon"

def ModeState.toJson (s : ModeState) : Json :=
  Json.mkObj [("mode", s.mode.toJson), ("pending", s.pending), ("abandoned", s.abandoned),
    ("serverStopAck", s.serverStopAck)]

def modeTransitionJson (s : ModeState) (e : ModeEvent) : Json :=
  let o := modeStep s e
  let head := [("state", s.toJson), ("event", e.toJson)]
  match o.reject with
  | none => Json.mkObj (head ++ [("result", Json.str "ok"), ("next", o.state.toJson),
      ("beyondCap", Json.bool (decide (modeCap < o.state.pending)))])
  | some r => Json.mkObj (head ++ [("result", Json.str "rejected"), ("reject", r.toJson)])

/-- Compact one line, deterministic (object keys sorted, fixed list orders). -/
def modeJson : Json :=
  let modes := [Mode.«local», .client, .server]
  Json.mkObj [
    ("schema", 1), ("cap", modeCap),
    ("modes", Json.arr (modes.map Mode.toJson).toArray),
    ("runs", Json.arr (modes.map fun m => Json.mkObj
      [("mode", m.toJson), ("server", m.runs.1), ("client", m.runs.2)]).toArray),
    ("alphabet", Json.arr (modeAlphabet.map ModeEvent.toJson).toArray),
    ("rejects", Json.arr ([ModeReject.pendingObligations, .serverStopUnconfirmed, .notClient,
      .notServer, .nothingPending].map ModeReject.toJson).toArray),
    ("init", ModeState.init.toJson),
    ("states", Json.arr (modeStates.map ModeState.toJson).toArray),
    ("transitions", Json.arr (modeStates.flatMap fun s =>
      modeAlphabet.map (modeTransitionJson s ·)).toArray)]

end SealTimer
