/-
Invariants I1 to I4 of the plan (node N1a), proved for every reachable state or transition.
-/
import SealTimer.Model

namespace SealTimer

/-! ## I1: `start` only when `approved_hash = command_hash` -/

/-- Every spawn is a `start` of an active timer whose approved hash equals its command hash. -/
theorem i1_spawn_needs_approval {s : State} {e : Event} (h : s.running < (step s e).running) :
    e = .start ∧ s.phase = .active ∧ ∃ c, s.command = some c ∧ s.approved = some c := by
  cases e <;> simp only [step] at h ⊢ <;> (repeat' split at h) <;> simp_all
  · rename_i hg; obtain ⟨_, _, hc, ha⟩ := hg
    cases hcmd : s.command <;> simp_all
  all_goals omega

/-- In every reachable state a running command is the approved one. -/
theorem i1_running_approved {s : State} (h : Reachable s) (hr : s.phase = .running) :
    ∃ c, s.command = some c ∧ s.approved = some c := by
  have ⟨hc, ha⟩ := (reachable_inv h).runningApproved hr
  cases hcmd : s.command <;> simp_all

/-- A pending (unapproved) timer never starts. -/
theorem i1_pending_never_starts {s : State} (h : s.phase = .pending) : step s .start = s := by
  simp [step, h]

/-! ## I2: at most one running process per timer; a due occurrence while running is skipped -/

theorem i2_at_most_one_running {s : State} (h : Reachable s) : s.running ≤ 1 :=
  (reachable_inv h).runningCap

/-- `start` never spawns while a process of this timer is in flight. -/
theorem i2_no_overlapping_start {s : State} (h : s.running ≠ 0) : step s .start = s := by
  simp [step, h]

/-- A due occurrence while the command runs is recorded as `skippedOverlap` and changes nothing
else. -/
theorem i2_due_while_running_skipped {s : State} (h : Reachable s) (hr : s.phase = .running) :
    step s .due = { s with last := some .skippedOverlap } := by
  have := (reachable_inv h).runningPhase hr
  simp [step, hr, this]

/-- Missed occurrences do not accumulate: `due` only records its outcome, so the state holds no
queue of occurrences and never spawns or moves the phase. -/
theorem i2_due_only_records {s : State} : ∃ o, step s .due = { s with last := o } := by
  simp only [step]
  repeat' split
  all_goals first | exact ⟨s.last, rfl⟩ | exact ⟨_, rfl⟩

/-! ## I3: at most three retries of consecutive failures, then `paused(failed)` -/

/-- In every reachable state the consecutive failures stay within one first run plus three
retries, and they are exhausted exactly in `paused(failed)`. -/
theorem i3_failures_bounded {s : State} (h : Reachable s) :
    s.failures ≤ maxRetries + 1 ∧ (s.phase = .paused .failed ↔ s.failures = maxRetries + 1) :=
  ⟨(reachable_inv h).failCap, (reachable_inv h).exhausted⟩

/-- No run starts once the retries are exhausted. -/
theorem i3_no_start_after_exhaustion {s : State} (h : Reachable s)
    (hs : s.running < (step s .start).running) : s.failures ≤ maxRetries := by
  have hi := reachable_inv h
  have ⟨_, hph, _⟩ := i1_spawn_needs_approval hs
  have := hi.failCap
  have : s.failures ≠ maxRetries + 1 := fun hf => by simp_all [hi.exhausted.mpr hf]
  omega

/-- A failed or timed-out run within the budget waits 30, 60 or 120 seconds before retry `n`. -/
theorem i3_failure_backs_off {s : State} {k : ExitKind} (h : Reachable s)
    (hr : s.phase = .running) (hk : k ≠ .ok) (hn : s.failures < maxRetries) :
    (step s (.exit k)).phase = .retrying (s.failures + 1) ∧
    (step s (.exit k)).retryWait = backoff (s.failures + 1) := by
  have := (reachable_inv h).runningPhase hr
  have hb : s.failures + 1 ≤ maxRetries := by omega
  cases k <;> simp_all [step]

/-- The failure after the third retry pauses the timer as `paused(failed)`. -/
theorem i3_exhaustion_pauses {s : State} {k : ExitKind} (h : Reachable s)
    (hr : s.phase = .running) (hk : k ≠ .ok) (hn : s.failures = maxRetries) :
    (step s (.exit k)).phase = .paused .failed := by
  have := (reachable_inv h).runningPhase hr
  cases k <;> simp_all [step, maxRetries]

/-- Retry `n` exists only for `1 ≤ n ≤ 3` and waits `backoff n` seconds. -/
theorem i3_retry_bounded {s : State} {n : Nat} (h : Reachable s) (hr : s.phase = .retrying n) :
    1 ≤ n ∧ n ≤ maxRetries ∧ s.failures = n ∧ s.retryWait = backoff n := by
  have ⟨h1, h2, h3, h4, _⟩ := (reachable_inv h).retrying n hr
  exact ⟨h2, h3, h1.symm, h4⟩

/-! ## I4: `editCommand` always returns to Pending -/

theorem i4_edit_pending {s : State} {c : Hash} :
    (step s (.editCommand c)).phase = .pending ∧ (step s (.editCommand c)).approved = none ∧
    (step s (.editCommand c)).command = some c := by
  simp [step]

/-- Any change of the command withdraws the approval: a new command needs a new GUI approval. -/
theorem i4_command_change_needs_reapproval {s : State} {e : Event}
    (h : (step s e).command ≠ s.command) :
    (step s e).phase = .pending ∧ (step s e).approved = none := by
  cases e <;> simp only [step] at h ⊢ <;> (repeat' split at h) <;> simp_all

/-- Only `approve` of the current command hash grants approval. -/
theorem i4_approval_only_by_approve {s : State} {e : Event} {a : Hash}
    (h : (step s e).approved = some a) (hb : s.approved ≠ some a) :
    e = .approve a ∧ s.phase = .pending ∧ s.command = some a := by
  cases e <;> simp only [step] at h ⊢ <;> (repeat' split at h) <;> simp_all

/-! ## Non-vacuity -/

/-- Success path: approve, due, start, exit 0. -/
example : run (State.init (some 1)) [.approve 1, .due, .start, .exit .ok] =
    { phase := .active, command := some 1, approved := some 1, running := 0, failures := 0,
      retryWait := 0, last := some .success } := by decide

/-- Retries then pause: 30 s, 60 s and 120 s backoff, then `paused(failed)` after the fourth
failure. -/
example :
    let s1 := run (State.init (some 1)) [.approve 1, .start, .exit .fail]
    let s2 := run s1 [.retryDue, .start, .exit .timeout]
    let s3 := run s2 [.retryDue, .start, .exit .fail]
    let s4 := run s3 [.retryDue, .start, .exit .fail]
    s1.phase = .retrying 1 ∧ s1.retryWait = 30 ∧ s2.phase = .retrying 2 ∧ s2.retryWait = 60 ∧
    s3.phase = .retrying 3 ∧ s3.retryWait = 120 ∧ s4.phase = .paused .failed ∧
    s4.failures = 4 ∧ step s4 .start = s4 := by decide

/-- A notification-only timer fires without a command and never runs anything. -/
example : run (State.init none) [.due, .start] =
    { (State.init none) with last := some .notified } := by decide

/-- An edit during a run returns to Pending; the old process's exit is only recorded. -/
example : run (State.init (some 1)) [.approve 1, .start, .editCommand 2, .approve 2, .due,
    .start, .exit .ok] =
    { phase := .active, command := some 2, approved := some 2, running := 0, failures := 0,
      retryWait := 0, last := some .success } := by decide

/-- A stale approval of the previous command hash does nothing. -/
example : run (State.init (some 1)) [.editCommand 2, .approve 1, .start] =
    { (State.init (some 2)) with phase := .pending } := by decide

end SealTimer
