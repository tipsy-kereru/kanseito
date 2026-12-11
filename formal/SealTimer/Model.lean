/-
seal-timer: the state machine of one timer.

Source: `docs/2026-12-10-seal-timer-discovery-and-plan.md`, decisions 3, 5, 8 and 13 and node N1a.
Readings the plan does not state are recorded as F1, F2, ... in `formal/FINDINGS.md`.

Time, processes, locks, the schedule (`next_due`) and file IO are outside the model. One `step`
is one store-lock section in Rust (`formal/README.md`, lock protocol). A command is represented
by its hash; the notification-only timer has no command.
-/
namespace SealTimer

/-- Hash of the approved content (Rust: SHA-256 of a canonical serialization of the command,
cwd and timeout, F15). -/
abbrev Hash := Nat

inductive PauseReason where
  /-- The user paused the timer. -/
  | user
  /-- The retries ran out (decision 5: `paused(failed)`). -/
  | failed
  deriving DecidableEq, Hashable, Repr, Inhabited

inductive Phase where
  /-- A command timer waiting for GUI approval. -/
  | pending
  | active
  /-- The command's process runs. -/
  | running
  /-- Waiting `backoff n` seconds before retry `n` (1 to 3). -/
  | retrying (n : Nat)
  | paused (r : PauseReason)
  deriving DecidableEq, Hashable, Repr, Inhabited

inductive ExitKind where
  | ok | fail | timeout
  deriving DecidableEq, Hashable, Repr, Inhabited

/-- What the last event recorded, for the run history. -/
inductive Outcome where
  /-- A notification-only timer fired. -/
  | notified
  | success
  | failed
  | timedOut
  /-- A fire found the command still running (decision 5: `skipped(overlap)`). -/
  | skippedOverlap
  /-- A fire fell inside a retry backoff; it is dropped, not queued. -/
  | skippedRetrying
  /-- A process vanished without an exit (crash, reboot; F18). -/
  | lost
  deriving DecidableEq, Hashable, Repr, Inhabited

inductive Event where
  /-- GUI approval of the command whose hash the dialog showed. -/
  | approve (h : Hash)
  /-- The command was set or changed to `h`. -/
  | editCommand (h : Hash)
  /-- `seal-timer fire <id>`: a schedule occurrence, a retry run or "fire now" (decision 8, F2).
  The only event that spawns. -/
  | fire
  /-- The process ended. A failed `spawn()` is `fire` followed by `exit .fail` (F19). -/
  | exit (k : ExitKind)
  /-- The run lock is free although `running > 0`: the runner died without an exit (F18). -/
  | recover
  /-- The backoff wait ended. -/
  | retryDue
  | pause
  | resume
  /-- GUI "reuse" of a finished one-shot timer (N12, F23). Whether the timer is finished (F14
  completed or F22 missed) is a schedule fact outside the model: Rust checks it before this
  event. The model takes it only from Active, the one phase a finished timer can be in. -/
  | reuse
  deriving DecidableEq, Hashable, Repr, Inhabited

structure State where
  phase : Phase
  /-- Current command, `none` for a notification-only timer. -/
  command : Option Hash
  /-- The command hash the user approved in the GUI. -/
  approved : Option Hash
  /-- Processes of this timer in flight. -/
  running : Nat
  /-- Consecutive failed, timed-out or lost runs. -/
  failures : Nat
  /-- Seconds to wait before the next retry, 0 when not retrying. -/
  retryWait : Nat
  last : Option Outcome
  deriving DecidableEq, Hashable, Repr, Inhabited

def maxRetries : Nat := 3

/-- Decision 5: exponential backoff 30 s, 60 s, 120 s. -/
def backoff : Nat → Nat
  | 1 => 30
  | 2 => 60
  | _ => 120

/-- A timer created with command `cmd`: a command timer starts pending (decision 3, F1). -/
def State.init (cmd : Option Hash) : State :=
  { phase := match cmd with | some _ => .pending | none => .active,
    command := cmd, approved := none, running := 0, failures := 0, retryWait := 0, last := none }

def ExitKind.outcome : ExitKind → Outcome
  | .ok => .success
  | .fail => .failed
  | .timeout => .timedOut

/-- The process ended with outcome `o` (`ok` tells success). Only a run of the current phase
`running` moves the phase; the end of an orphan process (F6, F8) is only recorded (F17). -/
def State.finish (s : State) (o : Outcome) (ok : Bool) : State :=
  if s.running = 0 then s
  else
    let s' := { s with running := 0, last := some o }
    if s.phase ≠ .running then s'
    else if ok then { s' with phase := .active, failures := 0 }
    else if s.failures + 1 ≤ maxRetries then
      { s' with phase := .retrying (s.failures + 1), failures := s.failures + 1,
                retryWait := backoff (s.failures + 1) }
    else { s' with phase := .paused .failed, failures := s.failures + 1 }

/-- One transition. An event that is not allowed in this state leaves it unchanged. -/
def step (s : State) : Event → State
  | .approve h =>
    if s.phase = .pending ∧ s.command = some h then
      { s with approved := some h, phase := .active } else s
  | .editCommand h =>
    { s with command := some h, approved := none, phase := .pending, failures := 0,
             retryWait := 0 }
  | .fire =>
    match s.phase with
    | .pending | .paused _ => s
    | .retrying _ => { s with last := some .skippedRetrying }
    | _ =>
      if s.running ≠ 0 then { s with last := some .skippedOverlap }
      else if s.command = none then { s with last := some .notified }
      else if s.phase = .active ∧ s.approved = s.command then
        { s with phase := .running, running := s.running + 1 }
      else s
  | .exit k => s.finish k.outcome (k = .ok)
  | .recover => s.finish .lost false
  | .retryDue =>
    match s.phase with
    | .retrying _ => { s with phase := .active, retryWait := 0 }
    | _ => s
  | .pause =>
    match s.phase with
    | .active | .running | .retrying _ => { s with phase := .paused .user, retryWait := 0 }
    | _ => s
  | .resume =>
    match s.phase with
    | .paused _ => { s with phase := .active, failures := 0 }
    | _ => s
  | .reuse =>
    -- Like a timer created again with the same command (`State.init`): a command timer goes
    -- back to Pending and loses its approval; a process still in flight stays counted (I2).
    if s.phase = .active then
      { s with phase := match s.command with | some _ => .pending | none => .active,
               approved := none, failures := 0, retryWait := 0, last := none }
    else s

def run (s : State) (es : List Event) : State :=
  es.foldl step s

/-! ## Invariant, its decision procedure and load normalization -/

structure Inv (s : State) : Prop where
  runningCap : s.running ≤ 1
  runningPhase : s.phase = .running → s.running = 1 ∧ s.command ≠ none
  /-- I1 in the store: every armed command timer holds the approval of its current command. -/
  armed : s.phase ≠ .pending → s.command ≠ none → s.approved = s.command
  noCommand : s.command = none → s.approved = none
  pending : s.phase = .pending → s.command ≠ none ∧ s.approved = none
  retrying : ∀ n, s.phase = .retrying n →
    n = s.failures ∧ 1 ≤ n ∧ n ≤ maxRetries ∧ s.retryWait = backoff n ∧ s.running = 0
  waitOnlyRetrying : (∀ n, s.phase ≠ .retrying n) → s.retryWait = 0
  failCap : s.failures ≤ maxRetries + 1
  exhausted : s.phase = .paused .failed ↔ s.failures = maxRetries + 1

/-- `Inv` as a check that Rust's `store.rs` runs on every loaded timer (`valid_iff_inv`). -/
def State.valid (s : State) : Bool :=
  decide (s.running ≤ 1) && decide (s.failures ≤ maxRetries + 1) &&
  (s.command.isSome || s.approved.isNone) &&
  (match s.phase with
   | .pending => s.command.isSome && s.approved.isNone
   | .running => s.running == 1 && s.command.isSome && s.approved == s.command
   | _ => s.command.isNone || s.approved == s.command) &&
  (match s.phase with
   | .retrying n => n == s.failures && 1 ≤ n && n ≤ maxRetries && s.retryWait == backoff n &&
       s.running == 0
   | _ => s.retryWait == 0) &&
  (match s.phase with
   | .paused .failed => s.failures == maxRetries + 1
   | _ => s.failures != maxRetries + 1)

/-- Demotion of a timer that fails `valid` on load (N1B-R1-05): back to Pending (command timer,
which needs a new GUI approval) or Active (notification-only), nothing running. Rust records
the demotion in the run history. -/
def State.demote (s : State) : State :=
  { phase := match s.command with | some _ => .pending | none => .active,
    command := s.command, approved := none, running := 0, failures := 0, retryWait := 0,
    last := s.last }

def State.normalize (s : State) : State :=
  if s.valid then s else s.demote

theorem valid_iff_inv (s : State) : s.valid = true ↔ Inv s := by
  obtain ⟨ph, c, a, r, f, w, l⟩ := s
  constructor
  · intro h
    rcases ph with _ | _ | _ | n | (_ | _) <;> cases c <;> cases a <;>
      simp [State.valid] at h <;> simp only [maxRetries] at h <;>
      (constructor <;> simp_all [maxRetries] <;> omega)
  · rintro ⟨hc, hrp, harm, hnc, hpu, hre, hw, hf, hx⟩
    simp only [] at *
    rcases ph with _ | _ | _ | n | (_ | _) <;> cases c <;> cases a <;>
      simp [State.valid] <;> simp only [maxRetries] at * <;> simp at * <;>
      (try subst_vars) <;> simp_all <;> omega

theorem inv_demote (s : State) : Inv s.demote := by
  cases h : s.command <;> constructor <;> simp [State.demote, h, maxRetries]

theorem inv_normalize (s : State) : Inv s.normalize := by
  unfold State.normalize
  split
  · exact (valid_iff_inv s).mp (by assumption)
  · exact inv_demote s

theorem normalize_of_inv {s : State} (h : Inv s) : s.normalize = s := by
  simp [State.normalize, (valid_iff_inv s).mpr h]

theorem inv_init (cmd : Option Hash) : Inv (State.init cmd) := by
  cases cmd <;> constructor <;> simp [State.init, maxRetries]

theorem inv_finish {s : State} {o : Outcome} {ok : Bool} (h : Inv s) : Inv (s.finish o ok) := by
  obtain ⟨hc, hrp, harm, hnc, hpu, hre, hw, hf, hx⟩ := h
  unfold State.finish
  split
  · exact ⟨hc, hrp, harm, hnc, hpu, hre, hw, hf, hx⟩
  · rename_i hr0
    have hw0 : s.retryWait = 0 := hw fun n hn => by
      have := (hre n hn).2.2.2.2; omega
    split
    · constructor <;> simp_all
    · rename_i hph
      have hph' : s.phase = .running := by simpa using hph
      have ⟨h1, hcmd⟩ := hrp hph'
      have hf3 : s.failures ≤ maxRetries := by
        cases hx' : decide (s.failures = maxRetries + 1) <;> simp_all
        omega
      split
      · constructor <;> simp_all
      · split <;> (constructor <;> simp_all [maxRetries] <;> omega)

theorem inv_step {s : State} {e : Event} (h : Inv s) : Inv (step s e) := by
  cases e with
  | exit k => exact inv_finish h
  | recover => exact inv_finish h
  | _ =>
    obtain ⟨hc, hrp, harm, hnc, hpu, hre, hw, hf, hx⟩ := h
    simp only [step]
    repeat' split
    all_goals
      first
      | exact ⟨hc, hrp, harm, hnc, hpu, hre, hw, hf, hx⟩
      | (constructor <;> simp_all [maxRetries] <;> omega)
      | (constructor <;> simp_all [maxRetries] <;> (intros; simp_all) <;> omega)

/-- States the theorems cover: created timers, timers loaded from the store after
`normalize`, and everything `step` reaches from them. -/
inductive Reachable : State → Prop where
  | init (cmd : Option Hash) : Reachable (State.init cmd)
  | load (s : State) : Reachable s.normalize
  | step {s : State} (e : Event) : Reachable s → Reachable (step s e)

theorem reachable_inv {s : State} (h : Reachable s) : Inv s := by
  induction h with
  | init cmd => exact inv_init cmd
  | load s => exact inv_normalize s
  | step _ _ ih => exact inv_step ih

end SealTimer
