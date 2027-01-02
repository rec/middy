module
prelude
public import Expected
import Anneal.MirWp

namespace Proof
open Trusted.MirAst Trusted.MirSemantics Anneal.MirWp

-- Check safety even for bytes which the decoder never passes to data_length.
private def bytes (n : Nat) : Nat :=
  letI : Decidable (Spec.pending n) := by unfold Spec.pending; infer_instance
  if Spec.pending n then Spec.count n else 2

private def runs (n : Nat) : Prop :=
  execProg (entryProgForBody Captured.program 0) 32 (Spec.input n)
    (fun out => out = Spec.result (bytes n))

private theorem extend {n : Nat} (last : runs n) (prev : ∀ i, i < n → runs i) :
    ∀ i, i < n.succ → runs i := by
  intro i hi
  cases Nat.eq_or_lt_of_le (Nat.le_of_lt_succ hi) with
  | inl eq => exact eq.symm ▸ last
  | inr lt => exact prev i lt

-- Reduce the captured MIR at each byte. Every leaf must return within the fuel.
set_option maxHeartbeats 8000000 in
set_option maxRecDepth 4096 in
private theorem execution : ∀ n, n < 256 → runs n := by
  repeat (refine extend ?_ ?_; rfl)
  exact fun n h => False.elim (Nat.not_lt_zero n h)

private theorem total (n : Nat) (bound : n < 256) :
    let entry := entryProgForBody Captured.program 0
    let expected := Spec.result (bytes n)
    SatisfiesPost entry (Spec.input n) (fun out => out = expected) ∧
      (¬ Diverges entry (Spec.input n)) ∧ Behavior entry (Spec.input n) expected := by
  have ⟨post, terminates, out, returned, eq⟩ :=
    wellFormed_and_spec_of_wp (entryProgForBody Captured.program 0)
      (Spec.input n) 32 (fun outcome => outcome = Spec.result (bytes n))
      (wpProg_of_execProg (execution n bound))
  exact ⟨post, terminates, eq ▸ returned⟩

public theorem verify : Expected.claim := by
  refine ⟨rfl, rfl, rfl, rfl, rfl, rfl, ?_, ?_⟩
  · intro id body found
    cases id with
    | succ id => cases found
    | zero =>
      have same : Captured.program.bodies[0] = body := Option.some.inj found
      subst body
      refine ⟨found, rfl, ?_⟩
      intro args valid _
      change checkArgsMatch args [.int .i8 false] = true at valid
      rw [checkArgsMatch_cons_iff] at valid
      let ⟨v, rest, argsEq, hv, tail⟩ := valid
      rw [checkArgsMatch_nil_iff] at tail
      subst argsEq
      subst tail
      rw [checkVal_int_iff] at hv
      let ⟨bits, valueEq, trunc⟩ := hv
      subst valueEq
      have bound : bits.toNat < 256 := by
        rw [← trunc, toNat_truncateBits]
        exact Nat.mod_lt _ (by decide)
      have repr : BitVec.ofNat 128 bits.toNat = bits :=
        bitVec_eq_of_toNat_eq (Nat.mod_eq_of_lt bits.isLt)
      have safe := (total bits.toNat bound).1.1
      unfold Spec.input at safe
      rw [repr] at safe
      exact safe
  · intro n bound pending
    have h := total n bound
    have len : bytes n = Spec.count n := by unfold bytes; exact if_pos pending
    rw [len] at h
    exact h

end Proof
