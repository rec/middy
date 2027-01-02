module
prelude
public import Trusted.MirSemantics

@[expose] public section
namespace Spec
open Trusted.MirAst Trusted.MirSemantics

noncomputable def byte (n : Nat) : ScalarVal :=
  ⟨.i8, false, truncateBits .i8 (BitVec.ofNat 128 n)⟩

-- Wire position 0..16383 corresponds to the signed interval -8192..8191.
noncomputable def bend (wire : Nat) : ScalarVal :=
  ⟨.i32, true, truncateBits .i32 (bvOfInt 128 (Int.ofNat wire - 8192))⟩

noncomputable def returns (p : Program) (id : Nat) (args : List Val)
    (value : ScalarVal) : Prop :=
  let entry := entryProgForBody p id
  let expected := TerminalOut.returned ⟨.scalar value, ⟨[]⟩⟩
  SatisfiesPost entry { args } (fun out => out = expected) ∧
    (¬ Diverges entry { args }) ∧ Behavior entry { args } expected

noncomputable def roundTrip (p : Program) (wire lo hi : Nat) : Prop :=
  returns p 0 [.scalar (byte lo), .scalar (byte hi)] (bend wire) ∧
  returns p 1 [.scalar (bend wire)] (byte hi) ∧
  returns p 2 [.scalar (bend wire)] (byte lo)

noncomputable def correct (p : Program) : Prop :=
  p.bodies.map Body.identity =
    ["rust-path-v1::decode", "rust-path-v1::high", "rust-path-v1::low"] ∧
  (∀ lo hi : Nat, lo < 128 → hi < 128 →
    lo + 128 * hi < 16384 ∧ roundTrip p (lo + 128 * hi) lo hi) ∧
  (∀ wire : Nat, wire < 16384 →
    ∃ lo hi : Nat, lo < 128 ∧ hi < 128 ∧ wire = lo + 128 * hi ∧
      roundTrip p wire lo hi)

noncomputable def specs : Specs := ⟨fun _ _ => True, correct⟩

end Spec
end
