module
prelude
public import Trusted.MirSemantics

@[expose] public section
namespace Spec
open Trusted.MirAst Trusted.MirSemantics

-- Only messages for which the decoder waits for a fixed number of data bytes.
def pending (status : Nat) : Prop :=
  (128 ≤ status ∧ status < 240) ∨ status = 241 ∨ status = 242 ∨ status = 243

-- MIDI 1.0 channel voice messages are classified by their high nibble.
def count (status : Nat) : Nat :=
  if status < 240 then
    if status / 16 = 12 then 1       -- Program Change
    else if status / 16 = 13 then 1  -- Channel Pressure
    else 2
  else if status = 242 then 2        -- Song Position Pointer
  else 1                             -- Quarter Frame or Song Select

def input (status : Nat) : Query :=
  { args := [.scalar ⟨.i8, false, BitVec.ofNat 128 status⟩] }

def result (bytes : Nat) : TerminalOut :=
  .returned ⟨.scalar ⟨.isize, false, BitVec.ofNat 128 bytes⟩, ⟨[]⟩⟩

noncomputable def correct (program : Program) : Prop :=
  let entry := entryProgForBody program 0
  ∀ status : Nat, status < 256 → pending status →
    let expected := result (count status)
    SatisfiesPost entry (input status) (fun out => out = expected) ∧
      (¬ Diverges entry (input status)) ∧ Behavior entry (input status) expected

noncomputable def specs : Specs := ⟨fun _ _ => True, correct⟩

end Spec
end
