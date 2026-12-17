import SealTimer

open SealTimer

/-- `gen-traces [out]`: write the conformance scenarios, by default to `fixtures/traces.json`. -/
def main (args : List String) : IO UInt32 := do
  let out := args.headD "fixtures/traces.json"
  let (states, saturated) := reachable
  unless saturated do
    IO.eprintln s!"state search hit the bound {searchBound} before saturating; nothing written"
    return 1
  unless modeClosed do
    IO.eprintln s!"mode state search did not close under cap {modeCap}; nothing written"
    return 1
  let text := render tracesJson
  IO.FS.writeFile out text
  if args.isEmpty then
    IO.FS.writeFile "fixtures/confirm.json" (confirmationJson.compress ++ "\n")
    IO.FS.writeFile "fixtures/mode.json" (modeJson.compress ++ "\n")
  let depth := states.foldl (fun d (_, _, p) => max d p.length) 0
  IO.println s!"{out}: {states.size} reachable states, max path {depth}, \
    {states.size * alphabet.length} transition traces, {scenarios.length} scenarios, \
    {loadStates.length} load checks, {text.utf8ByteSize} bytes"
  return 0
