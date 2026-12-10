/-
seal-timer: the state machine of one timer.

Source: `docs/2026-12-10-seal-timer-discovery-and-plan.md`, decisions 3, 5 and 13 and node N1a.
Readings the plan does not state are recorded as F1, F2, ... in `formal/FINDINGS.md`.

Time, processes, the schedule (`next_due`) and file IO are outside the model. A command is
represented by its hash; the notification-only timer has no command.
-/
namespace SealTimer

/-- Hash of the command text (Rust: SHA-256 of the command, cwd and timeout). -/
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
  /-- A due occurrence found the command still running (decision 5: `skipped(overlap)`). -/
  | skippedOverlap
  /-- A due occurrence fell inside a retry backoff; it is dropped, not queued. -/
  | skippedRetrying
  deriving DecidableEq, Hashable, Repr, Inhabited

inductive Event where
  /-- GUI approval of the command whose hash the dialog showed. -/
  | approve (h : Hash)
  /-- The command was set or changed to `h`. -/
  | editCommand (h : Hash)
  /-- The schedule reached an occurrence (or "fire now"). -/
  | due
  /-- The runner spawns the command. -/
  | start
  /-- The process ended. -/
  | exit (k : ExitKind)
  /-- The backoff wait ended. -/
  | retryDue
  | pause
  | resume
  deriving DecidableEq, Hashable, Repr, Inhabited

structure State where
  phase : Phase
  /-- Current command, `none` for a notification-only timer. -/
  command : Option Hash
  /-- The command hash the user approved in the GUI. -/
  approved : Option Hash
  /-- Processes of this timer in flight. -/
  running : Nat
  /-- Consecutive failed or timed-out runs. -/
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

/-- One transition. An event that is not allowed in this state leaves it unchanged. -/
def step (s : State) : Event → State
  | .approve h =>
    if s.phase = .pending ∧ s.command = some h then
      { s with approved := some h, phase := .active } else s
  | .editCommand h =>
    { s with command := some h, approved := none, phase := .pending, failures := 0,
             retryWait := 0 }
  | .due =>
    match s.phase with
    | .pending | .paused _ => s
    | .retrying _ => { s with last := some .skippedRetrying }
    | _ =>
      if s.running ≠ 0 then { s with last := some .skippedOverlap }
      else if s.command = none then { s with last := some .notified }
      else s
  | .start =>
    if s.phase = .active ∧ s.running = 0 ∧ s.command ≠ none ∧ s.approved = s.command then
      { s with phase := .running, running := s.running + 1 } else s
  | .exit k =>
    if s.running = 0 then s
    else
      let s' := { s with running := s.running - 1, last := some k.outcome }
      if s.phase ≠ .running then s'
      else match k with
        | .ok => { s' with phase := .active, failures := 0 }
        | _ =>
          if s.failures + 1 ≤ maxRetries then
            { s' with phase := .retrying (s.failures + 1), failures := s.failures + 1,
                      retryWait := backoff (s.failures + 1) }
          else { s' with phase := .paused .failed, failures := s.failures + 1 }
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

def run (s : State) (es : List Event) : State :=
  es.foldl step s

inductive Reachable : State → Prop where
  | init (cmd : Option Hash) : Reachable (State.init cmd)
  | step {s : State} (e : Event) : Reachable s → Reachable (step s e)

/-! ## Invariant of every reachable state -/

structure Inv (s : State) : Prop where
  runningCap : s.running ≤ 1
  runningPhase : s.phase = .running → s.running = 1
  runningApproved : s.phase = .running → s.command ≠ none ∧ s.approved = s.command
  pendingUnapproved : s.phase = .pending → s.approved = none
  retrying : ∀ n, s.phase = .retrying n →
    n = s.failures ∧ 1 ≤ n ∧ n ≤ maxRetries ∧ s.retryWait = backoff n ∧ s.running = 0
  waitOnlyRetrying : (∀ n, s.phase ≠ .retrying n) → s.retryWait = 0
  failCap : s.failures ≤ maxRetries + 1
  exhausted : s.phase = .paused .failed ↔ s.failures = maxRetries + 1

theorem inv_init (cmd : Option Hash) : Inv (State.init cmd) := by
  cases cmd <;> constructor <;> simp [State.init, maxRetries]

theorem inv_step {s : State} {e : Event} (h : Inv s) : Inv (step s e) := by
  obtain ⟨hc, hrp, hra, hpu, hre, hw, hf, hx⟩ := h
  cases e with
  | exit k =>
    simp only [step]
    split
    · exact ⟨hc, hrp, hra, hpu, hre, hw, hf, hx⟩
    · split
      · rename_i hr0 hph
        have hw0 : s.retryWait = 0 := hw fun n hn => by
          have := (hre n hn).2.2.2.2; omega
        constructor <;> simp_all <;> omega
      · rename_i hr0 hph
        have hph' : s.phase = .running := by simpa using hph
        have h1 := hrp hph'
        have hw0 : s.retryWait = 0 := hw fun n hn => by simp_all
        have hf3 : s.failures ≤ maxRetries := by
          cases hx' : decide (s.failures = maxRetries + 1) <;> simp_all
          omega
        cases k <;> simp only [] <;> (try split) <;>
          (constructor <;> simp_all [maxRetries] <;> omega)
  | _ =>
    simp only [step]
    repeat' split
    all_goals
      first
      | exact ⟨hc, hrp, hra, hpu, hre, hw, hf, hx⟩
      | (constructor <;> simp_all [maxRetries] <;> omega)
      | (constructor <;> simp_all [maxRetries] <;> (intros; simp_all) <;> omega)

theorem reachable_inv {s : State} (h : Reachable s) : Inv s := by
  induction h with
  | init cmd => exact inv_init cmd
  | step _ _ ih => exact inv_step ih

end SealTimer
