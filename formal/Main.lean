import SealTimer

open SealTimer

/-- `gen-traces [out]`: write the conformance scenarios, by default to `fixtures/traces.json`. -/
def main (args : List String) : IO UInt32 := do
  let out := args.headD "fixtures/traces.json"
  let text := render tracesJson
  IO.FS.writeFile out text
  let depth := reachable.foldl (fun d (_, _, p) => max d p.length) 0
  IO.println s!"{out}: {reachable.size} reachable states, max path {depth}, \
    {reachable.size * alphabet.length} transition traces, {scenarios.length} scenarios, \
    {text.utf8ByteSize} bytes"
  return 0
