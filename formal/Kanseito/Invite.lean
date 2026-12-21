/- One invitation. `valid` includes the secret, deadline and validated device request.
   A link preview is not consent. The server serializes redemption and deletion.
   Device identity is independent of the display name. -/
namespace Kanseito.Invite

inductive State where
  | available
  | bound (device : Nat)
  | revoked
  deriving DecidableEq

def redeem (s : State) (device : Nat) (valid consent : Bool) : State :=
  match s with
  | .available => if valid && consent then .bound device else .available
  | _ => s

def remove (_ : State) : State := .revoked

def authorized (s : State) (device : Nat) : Prop := s = .bound device

theorem consent_required (d : Nat) (v c : Bool) :
    authorized (redeem .available d v c) d ↔ v = true ∧ c = true := by
  cases v <;> cases c <;> simp [authorized, redeem]

theorem one_device (first second : Nat) (v c : Bool) :
    authorized (redeem (.bound first) second v c) second ↔ first = second := by
  simp [authorized, redeem]

theorem deletion_wins (s : State) (d : Nat) (v c : Bool) :
    remove (redeem s d v c) = redeem (remove s) d v c ∧
    ¬ authorized (redeem (remove s) d v c) d := by
  simp [remove, redeem, authorized]

example : authorized (redeem .available 42 true true) 42 := rfl
example : ¬ authorized (redeem (.bound 42) 7 true true) 7 := by
  simp [one_device]

#print axioms consent_required
#print axioms one_device
#print axioms deletion_wins
end Kanseito.Invite
