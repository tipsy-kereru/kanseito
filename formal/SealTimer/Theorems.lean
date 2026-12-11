/-
Invariants I1 to I4 of the plan (node N1a), proved for every reachable state or transition.
`Reachable` includes timers loaded from the store after `State.normalize`.
-/
import SealTimer.Model

namespace SealTimer

/-- Events that count as a failed run (decision 5; `recover` by F18). -/
def Event.isFailure : Event → Bool
  | .exit .fail | .exit .timeout | .recover => true
  | _ => false

/-! ## I1: a process starts only when `approved_hash = command_hash` -/

/-- Every spawn is a `fire` of an active timer whose approved hash equals its command hash. -/
theorem i1_spawn_needs_approval {s : State} {e : Event} (h : s.running < (step s e).running) :
    e = .fire ∧ s.phase = .active ∧ ∃ c, s.command = some c ∧ s.approved = some c := by
  cases e <;> simp only [step, State.finish] at h ⊢ <;> (repeat' split at h) <;> simp_all
  all_goals first
    | omega
    | (rename_i hg; obtain ⟨_, ha⟩ := hg; cases hcmd : s.command <;> simp_all)

/-- In every reachable state an armed command timer (any phase but Pending) holds the approval
of its current command; this is the form of I1 that the store keeps. -/
theorem i1_armed_approved {s : State} (h : Reachable s) (hp : s.phase ≠ .pending)
    (hc : s.command ≠ none) : s.approved = s.command :=
  (reachable_inv h).armed hp hc

/-- In every reachable state a running command is the approved one. -/
theorem i1_running_approved {s : State} (h : Reachable s) (hr : s.phase = .running) :
    ∃ c, s.command = some c ∧ s.approved = some c := by
  have hi := reachable_inv h
  have hc := (hi.runningPhase hr).2
  have ha := hi.armed (by simp [hr]) hc
  cases hcmd : s.command <;> simp_all

/-- A pending (unapproved) timer never starts. -/
theorem i1_pending_never_starts {s : State} (h : s.phase = .pending) : step s .fire = s := by
  simp [step, h]

/-! ## I2: at most one running process per timer; a fire while running is skipped -/

theorem i2_at_most_one_running {s : State} (h : Reachable s) : s.running ≤ 1 :=
  (reachable_inv h).runningCap

/-- A fire while a process of this timer is in flight records `skippedOverlap` and changes
nothing else, in every state (also an orphan process after F6 or F8). -/
theorem i2_fire_while_running_skipped {s : State} (hr : s.running ≠ 0)
    (hp : s.phase = .active ∨ s.phase = .running) :
    step s .fire = { s with last := some .skippedOverlap } := by
  rcases hp with hp | hp <;> simp [step, hp, hr]

/-- A fire never spawns a second process. -/
theorem i2_no_overlapping_fire {s : State} (hr : s.running ≠ 0) :
    (step s .fire).running = s.running := by
  simp only [step]; (repeat' split) <;> simp_all

/-- Missed occurrences do not accumulate: a fire either starts the one run or only records its
outcome, so the state holds no queue of occurrences. -/
theorem i2_fire_starts_or_records {s : State} :
    (∃ o, step s .fire = { s with last := o }) ∨
    step s .fire = { s with phase := .running, running := s.running + 1 } := by
  simp only [step]
  repeat' split
  all_goals first
    | exact Or.inl ⟨s.last, rfl⟩
    | exact Or.inl ⟨_, rfl⟩
    | exact Or.inr rfl

/-- A fire during a retry backoff is dropped and recorded as `skippedRetrying`. -/
theorem i2_fire_during_backoff_dropped {s : State} {n : Nat} (hp : s.phase = .retrying n) :
    step s .fire = { s with last := some .skippedRetrying } := by
  simp [step, hp]

/-! ## I3: at most three retries of consecutive failures, then `paused(failed)` -/

/-- In every reachable state the consecutive failures stay within one first run plus three
retries, and they are exhausted exactly in `paused(failed)`. -/
theorem i3_failures_bounded {s : State} (h : Reachable s) :
    s.failures ≤ maxRetries + 1 ∧ (s.phase = .paused .failed ↔ s.failures = maxRetries + 1) :=
  ⟨(reachable_inv h).failCap, (reachable_inv h).exhausted⟩

/-- No run starts once the retries are exhausted. -/
theorem i3_no_start_after_exhaustion {s : State} (h : Reachable s)
    (hs : s.running < (step s .fire).running) : s.failures ≤ maxRetries := by
  have hi := reachable_inv h
  have ⟨_, hph, _⟩ := i1_spawn_needs_approval hs
  have := hi.failCap
  have : s.failures ≠ maxRetries + 1 := fun hf => by simp_all [hi.exhausted.mpr hf]
  omega

/-- A failed, timed-out or lost run within the budget waits 30, 60 or 120 seconds before
retry `n`. -/
theorem i3_failure_backs_off {s : State} {e : Event} (h : Reachable s)
    (hr : s.phase = .running) (he : e.isFailure) (hn : s.failures < maxRetries) :
    (step s e).phase = .retrying (s.failures + 1) ∧
    (step s e).retryWait = backoff (s.failures + 1) ∧ (step s e).failures = s.failures + 1 := by
  have := ((reachable_inv h).runningPhase hr).1
  have hb : s.failures + 1 ≤ maxRetries := by omega
  cases e with
  | exit k => cases k <;> simp_all [step, State.finish, Event.isFailure]
  | recover => simp_all [step, State.finish]
  | _ => simp [Event.isFailure] at he

/-- The failure after the third retry pauses the timer as `paused(failed)`. -/
theorem i3_exhaustion_pauses {s : State} {e : Event} (h : Reachable s)
    (hr : s.phase = .running) (he : e.isFailure) (hn : s.failures = maxRetries) :
    (step s e).phase = .paused .failed := by
  have := ((reachable_inv h).runningPhase hr).1
  cases e with
  | exit k => cases k <;> simp_all [step, State.finish, Event.isFailure, maxRetries]
  | recover => simp_all [step, State.finish, maxRetries]
  | _ => simp [Event.isFailure] at he

/-- The end of a backoff keeps the count of consecutive failures, so failures accumulate across
retries. -/
theorem i3_retry_due_preserves_failures {s : State} :
    (step s .retryDue).failures = s.failures := by
  simp only [step]; split <;> rfl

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
  cases e <;> simp only [step, State.finish] at h ⊢ <;> (repeat' split at h) <;> simp_all

/-- Only `approve` of the current command hash grants approval. -/
theorem i4_approval_only_by_approve {s : State} {e : Event} {a : Hash}
    (h : (step s e).approved = some a) (hb : s.approved ≠ some a) :
    e = .approve a ∧ s.phase = .pending ∧ s.command = some a := by
  cases e <;> simp only [step, State.finish] at h ⊢ <;> (repeat' split at h) <;> simp_all

/-! ## Crash recovery (F18) and load validation (N1B-R1-05) -/

/-- `recover` leaves no process in flight, so the timer cannot stay stuck at `running = 1`. -/
theorem recover_clears {s : State} : (step s .recover).running = 0 := by
  simp only [step, State.finish]; (repeat' split) <;> simp_all

/-- A lost run of the current phase counts as a failure (I3 rules), and is recorded as `lost`. -/
theorem recover_counts_failure {s : State} (h : Reachable s) (hr : s.phase = .running) :
    (step s .recover).failures = s.failures + 1 ∧ (step s .recover).last = some .lost := by
  have := ((reachable_inv h).runningPhase hr).1
  simp only [step, State.finish]
  (repeat' split) <;> simp_all

/-- Every loaded timer satisfies the invariant after normalization, and a valid one is kept
unchanged. -/
theorem load_normalizes {s : State} : Inv s.normalize ∧ (s.valid = true → s.normalize = s) :=
  ⟨inv_normalize s, fun h => normalize_of_inv ((valid_iff_inv s).mp h)⟩

/-- A demoted command timer needs a new GUI approval before it can run. -/
theorem demote_needs_approval {s : State} (hc : s.command ≠ none) :
    s.demote.phase = .pending ∧ s.demote.approved = none ∧ s.demote.running = 0 := by
  cases h : s.command <;> simp_all [State.demote]

/-! ## Reuse of a finished timer (N12, F23) -/

/-- Reuse is refused outside Active: a timer that is pending, running, retrying or paused is not
finished, and the event leaves it unchanged. -/
theorem reuse_only_when_active {s : State} (h : s.phase ≠ .active) : step s .reuse = s := by
  simp [step, h]

/-- Reuse keeps the command and the count of processes in flight (an orphan run stays counted,
I2), and it never starts a process. -/
theorem reuse_keeps_command_running {s : State} :
    (step s .reuse).command = s.command ∧ (step s .reuse).running = s.running := by
  simp only [step]; split <;> simp

/-- Reusing a command timer withdraws its approval: it is Pending again and needs a new GUI
approval of its command (decision 3). -/
theorem reuse_command_pending {s : State} (ha : s.phase = .active) (hc : s.command ≠ none) :
    (step s .reuse).phase = .pending ∧ (step s .reuse).approved = none := by
  cases h : s.command <;> simp_all [step]

/-- Reusing a notification-only timer makes it active again with a fresh history state, like
`State.init none` apart from processes in flight. -/
theorem reuse_notify_active {s : State} (ha : s.phase = .active) (hc : s.command = none) :
    step s .reuse = { State.init none with running := s.running } := by
  simp [step, ha, hc, State.init]

/-- Without an `approve` event a timer without approval never gains one and never starts a
process (processes in flight can only end). -/
theorem no_spawn_without_approve {s : State} {es : List Event} (ha : s.approved = none)
    (hes : ∀ h, Event.approve h ∉ es) :
    (run s es).approved = none ∧ (run s es).running ≤ s.running := by
  induction es generalizing s with
  | nil => exact ⟨ha, Nat.le_refl _⟩
  | cons e es ih =>
    have he : ∀ h, e ≠ .approve h := fun h heq => hes h (by simp [heq])
    have hes' : ∀ h, Event.approve h ∉ es := fun h hm => hes h (by simp [hm])
    have ha' : (step s e).approved = none := by
      cases hs : (step s e).approved with
      | none => rfl
      | some a =>
        exact absurd (i4_approval_only_by_approve hs (by simp [ha])).1 (he a)
    have hr' : (step s e).running ≤ s.running := by
      apply Nat.le_of_not_lt
      intro hlt
      obtain ⟨_, _, c, _, hac⟩ := i1_spawn_needs_approval hlt
      simp [ha] at hac
    have := ih ha' hes'
    exact ⟨this.1, Nat.le_trans this.2 hr'⟩

/-- The safety property of reuse: after reusing a command timer, no event sequence without a
new GUI `approve` regains approval or starts its command. -/
theorem reuse_needs_new_approval {s : State} {es : List Event} (ha : s.phase = .active)
    (hc : s.command ≠ none) (hes : ∀ h, Event.approve h ∉ es) :
    (run (step s .reuse) es).running ≤ s.running ∧ (run (step s .reuse) es).approved = none := by
  have h := no_spawn_without_approve (reuse_command_pending ha hc).2 hes
  exact ⟨(reuse_keeps_command_running (s := s)).2 ▸ h.2, h.1⟩

/-! ## Non-vacuity -/

/-- Success path: approve, fire, exit 0. -/
example : run (State.init (some 1)) [.approve 1, .fire, .exit .ok] =
    { phase := .active, command := some 1, approved := some 1, running := 0, failures := 0,
      retryWait := 0, last := some .success } := by decide

/-- Retries then pause: 30 s, 60 s and 120 s backoff, then `paused(failed)` after the fourth
failure; a lost run counts like a failure. -/
example :
    let s1 := run (State.init (some 1)) [.approve 1, .fire, .exit .fail]
    let s2 := run s1 [.retryDue, .fire, .exit .timeout]
    let s3 := run s2 [.retryDue, .fire, .recover]
    let s4 := run s3 [.retryDue, .fire, .exit .fail]
    s1.phase = .retrying 1 ∧ s1.retryWait = 30 ∧ s2.phase = .retrying 2 ∧ s2.retryWait = 60 ∧
    s3.phase = .retrying 3 ∧ s3.retryWait = 120 ∧ s3.last = some .lost ∧
    s4.phase = .paused .failed ∧ s4.failures = 4 ∧ step s4 .fire = s4 := by decide

/-- A notification-only timer fires without a command and never runs anything. -/
example : run (State.init none) [.fire] = { (State.init none) with last := some .notified } := by
  decide

/-- Two concurrent fires: the second is recorded as `skippedOverlap`. -/
example : (run (State.init (some 1)) [.approve 1, .fire, .fire]).last = some .skippedOverlap ∧
    (run (State.init (some 1)) [.approve 1, .fire, .fire]).running = 1 := by decide

/-- An edit during a run returns to Pending; the old process's exit is only recorded. -/
example : run (State.init (some 1)) [.approve 1, .fire, .editCommand 2, .approve 2, .fire,
    .exit .ok, .fire] =
    { phase := .running, command := some 2, approved := some 2, running := 1, failures := 0,
      retryWait := 0, last := some .success } := by decide

/-- A stale approval of the previous command hash does nothing. -/
example : run (State.init (some 1)) [.editCommand 2, .approve 1, .fire] =
    { (State.init (some 2)) with phase := .pending } := by decide

/-- A tampered store (Active, approval of another command) is demoted to Pending on load. -/
example : (State.mk .active (some 2) (some 1) 0 0 0 none).normalize = State.init (some 2) := by
  decide

/-- Reusing a fired notification-only timer gives a fresh active timer that fires again. -/
example : run (State.init none) [.fire, .reuse] = State.init none ∧
    (run (State.init none) [.fire, .reuse, .fire]).last = some .notified := by decide

/-- Reusing a command timer after a successful run returns it to Pending: `fire` does nothing
until the command is approved again, then it runs. -/
example :
    let s := run (State.init (some 1)) [.approve 1, .fire, .exit .ok, .reuse]
    s = State.init (some 1) ∧ step s .fire = s ∧ (run s [.approve 1, .fire]).phase = .running := by
  decide

/-- Reuse is refused while the timer runs, waits for a retry or is paused. -/
example :
    let r := run (State.init (some 1)) [.approve 1, .fire]
    let w := run r [.exit .fail]
    let p := run (State.init (some 1)) [.approve 1, .pause]
    step r .reuse = r ∧ step w .reuse = w ∧ step p .reuse = p ∧ p.approved = some 1 := by
  decide

/-- Reuse while an orphan process of the previous command runs: Pending, the orphan stays
counted, and the next `fire` after approval is skipped until it exits (I2). -/
example :
    let s := run (State.init (some 1)) [.approve 1, .fire, .editCommand 2, .approve 2, .reuse]
    s = { State.init (some 2) with running := 1 } ∧
    (run s [.approve 2, .fire]).last = some .skippedOverlap := by
  decide

end SealTimer
