import Lean.Data.Json

namespace SealTimer

-- A slot key includes enrollment, device, occurrence and issued version. An approved
-- decision must additionally match its receipt. Inputs describe verified facts.
inductive CheckMode | normal | pin | server | localPin deriving DecidableEq
inductive Receipt | queued | displayed | decided | closed deriving DecidableEq
inductive Action | show | confirm | validPin | operator | bot | applyDecision | restart deriving DecidableEq

def receiptStep (mode : CheckMode) (s : Receipt) (a : Action)
    (sameKey delegated : Bool) : Receipt :=
  if !sameKey then s else
  match s, a with
  | .queued, .show => .displayed
  | .displayed, .confirm => if mode = .normal then .closed else s
  | .displayed, .validPin => match mode with
    | .pin => .decided
    | .localPin => .closed
    | _ => s
  | .displayed, .operator => if mode = .server then .decided else s
  | .displayed, .bot => if mode = .server ∧ delegated then .decided else s
  | .decided, .applyDecision => .closed
  | _, _ => s

theorem other_slot_unchanged (m s a d) : receiptStep m s a false d = s := by rfl
theorem receipt_restart (m s k d) : receiptStep m s .restart k d = s := by
  cases k <;> cases s <;> rfl
theorem receipt_single_use (m a k d) : receiptStep m .closed a k d = .closed := by
  cases k <;> rfl
theorem receipt_agent_authority (m k d) (h : receiptStep m .displayed .bot k d = .decided) :
    m = .server ∧ k = true ∧ d = true := by
  cases k <;> cases m <;> cases d <;> simp_all [receiptStep]
theorem protected_close (a k d) : receiptStep .server .displayed a k d ≠ .closed := by
  cases a <;> cases k <;> cases d <;> decide
theorem managed_pin_authority (a k d) (h : receiptStep .pin .displayed a k d ≠ .displayed) :
    a = .validPin ∧ k = true := by
  cases k <;> cases a <;> simp_all [receiptStep]

-- Known idempotency key: replay identical input without mutating, conflict otherwise.
inductive WriteGate | deny | replay | mutate deriving DecidableEq

def writeGate (authorized current known identical : Bool) : WriteGate :=
  if !authorized then .deny else if known then
    if identical then .replay else .deny
  else if current then .mutate else .deny

theorem write_once (a v k i) (h : writeGate a v k i = .mutate) :
    a = true ∧ v = true ∧ k = false := by
  cases a <;> cases v <;> cases k <;> cases i <;> simp_all [writeGate]
theorem no_replay_revoked (v k i) : writeGate false v k i = .deny := by rfl

example : receiptStep .server .displayed .bot true true = .decided := by decide
example : receiptStep .pin .decided .applyDecision true false = .closed := by decide
example : writeGate true false true true = .replay := by decide
-- Counterexample to using device match alone as bot authorization.
example : receiptStep .server .displayed .bot true false ≠ .decided := by decide

def confirmationJson : Lean.Json := Id.run do
  let mut rows := #[]
  for m in [CheckMode.normal, .pin, .server, .localPin] do
    for s in [Receipt.queued, .displayed, .decided, .closed] do
      for a in [Action.show, .confirm, .validPin, .operator, .bot, .applyDecision, .restart] do
        for k in [false, true] do
          for d in [false, true] do
            rows := rows.push (Lean.toJson [m.ctorIdx, s.ctorIdx, a.ctorIdx, k.toNat, d.toNat,
              (receiptStep m s a k d).ctorIdx])
  let mut gates := #[]
  for a in [false, true] do
    for v in [false, true] do
      for k in [false, true] do
        for i in [false, true] do
          gates := gates.push (Lean.toJson [a.toNat, v.toNat, k.toNat, i.toNat, (writeGate a v k i).ctorIdx])
  return Lean.Json.mkObj [("receipts", .arr rows), ("writes", .arr gates)]
end SealTimer
